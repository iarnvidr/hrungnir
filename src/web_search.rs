//! An explicit DuckDuckGo search returns links, never trusted thread data.
use crate::app_links::{self, AppLink};
use scraper::{Html, Selector};
use serde::Serialize;
use std::{collections::HashSet, sync::Arc, time::Duration};
use url::Url;

const LIMIT: usize = 2 * 1024 * 1024;
const VERIFY: &str = "DuckDuckGo requested verification. Open interactive search to continue.";

#[derive(Serialize)]
pub struct Hit {
    pub link: AppLink,
    pub title: String,
    pub snippet: String,
}

fn community(input: Option<&str>) -> Result<Option<String>, String> {
    input.map(|name| {
        let url = crate::browsing::subreddit_url(name).map_err(|e| e.to_string())?;
        Ok(url.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned())
    }).transpose()
}

pub fn search_url(query: &str, subreddit: Option<&str>, interactive: bool) -> Result<Url, String> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
        return Err("Enter a search of 1–256 characters".into());
    }
    let path = community(subreddit)?.map(|s| format!("/r/{s}")).unwrap_or_default();
    let mut url = Url::parse(if interactive {
        "https://duckduckgo.com/"
    } else {
        "https://html.duckduckgo.com/html/"
    }).map_err(|e| e.to_string())?;
    url.query_pairs_mut().append_pair("q", &format!("site:reddit.com{path} {query}"));
    Ok(url)
}

/// Decode one provider link locally. Never request a tracking redirect or an ad.
pub fn discussion(href: &str, subreddit: Option<&str>) -> Option<AppLink> {
    let absolute = if href.starts_with("//") {
        format!("https:{href}")
    } else if href.starts_with("/l/") {
        format!("https://duckduckgo.com{href}")
    } else {
        href.to_owned()
    };
    let url = Url::parse(&absolute).ok()?;
    let target = if url.scheme() == "https"
        && matches!(url.host_str(), Some("duckduckgo.com" | "html.duckduckgo.com"))
        && url.username().is_empty() && url.password().is_none() && url.port().is_none()
        && url.path() == "/l/"
    {
        let mut targets = url.query_pairs().filter(|(k, _)| k == "uddg");
        let value = targets.next()?.1.into_owned();
        if targets.next().is_some() { return None; }
        value
    } else {
        absolute
    };
    if !target.starts_with("https://") { return None; }
    let link = app_links::parse(&target)?;
    if link.kind != "post" || subreddit.is_some_and(|s| !link.subreddit.eq_ignore_ascii_case(s)) {
        return None;
    }
    Some(link)
}

fn parse(html: &str, subreddit: Option<&str>) -> Result<Vec<Hit>, String> {
    let doc = Html::parse_document(html);
    let sel = |s| Selector::parse(s).expect("static result selector");
    if doc.select(&sel("#challenge-form, .anomaly-modal")).next().is_some() {
        return Err(VERIFY.into());
    }
    let result = sel(".result");
    let title = sel("a.result__a");
    let snippet = sel(".result__snippet");
    if doc.select(&title).next().is_none()
        && doc.select(&sel(".no-results, .no-results__message")).next().is_none()
    {
        return Err("DuckDuckGo did not return a readable results page.".into());
    }
    let mut seen = HashSet::new();
    Ok(doc.select(&result).filter_map(|row| {
        if row.value().classes().any(|c| c == "result--ad") { return None; }
        let anchor = row.select(&title).next()?;
        let link = discussion(anchor.attr("href")?, subreddit)?;
        let title: String = anchor.text().flat_map(str::chars).take(512).collect();
        if title.trim().is_empty() || !seen.insert(link.id.clone()?) { return None; }
        let snippet = row.select(&snippet).next().map(|el| {
            el.text().flat_map(str::chars).take(320).collect()
        }).unwrap_or_default();
        Some(Hit { link, title, snippet })
    }).take(30).collect())
}

pub async fn search(query: &str, subreddit: Option<&str>) -> Result<Vec<Hit>, String> {
    let url = search_url(query, subreddit, false)?;
    let client = reqwest::Client::builder()
        .dns_resolver(Arc::new(crate::linked_content::PublicDns))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .user_agent("Hrungnir/0.6 (user-requested discussion search)")
        .build().map_err(|_| "Could not start web search")?;
    let mut response = client.get(url).header("Accept", "text/html").send().await
        .map_err(|_| "Could not reach DuckDuckGo. Check your connection.")?;
    match response.status().as_u16() {
        200 => {}
        202 => return Err(VERIFY.into()),
        status => return Err(format!("DuckDuckGo returned HTTP {status}.")),
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Incomplete DuckDuckGo response")? {
        if body.len() + chunk.len() > LIMIT { return Err("Search response too large".into()); }
        body.extend_from_slice(&chunk);
    }
    parse(&String::from_utf8_lossy(&body), community(subreddit)?.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_scoped_ordered_and_deduplicated() {
        let html = r#"
          <div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.reddit.com%2Fr%2FRust%2Fcomments%2Fabc123%2Fhello%2F&amp;rut=xyz">Learn <b>Rust</b></a><a class="result__snippet">A &amp; B</a></div>
          <div class="result"><a class="result__a" href="https://reddit.com/r/rust/comments/abc123/">duplicate</a></div>
          <div class="result"><a class="result__a" href="https://reddit.com/r/soccer/comments/def123/">other</a></div>
          <div class="result result--ad"><a class="result__a" href="https://reddit.com/r/rust/comments/aaa123/">ad</a></div>"#;
        let rows = parse(html, Some("rust")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Learn Rust");
        assert_eq!(rows[0].snippet, "A & B");
        assert_eq!(rows[0].link.url, "https://www.reddit.com/r/rust/comments/abc123/hello/");
        assert_eq!(parse(html, None).unwrap()[1].title, "other");
    }

    #[test]
    fn rejects_non_posts_and_distinguishes_challenges_from_no_results() {
        for href in ["https://reddit.com/r/rust/", "https://reddit.com.example/r/rust/comments/aaa/",
            "https://duckduckgo.com/l/?uddg=file:///tmp/x", "hrungnir://open?url=x",
            "https://evil.example/l/?uddg=https://www.reddit.com/r/rust/comments/aaa/"] {
            assert!(discussion(href, None).is_none());
        }
        assert!(parse("<form id='challenge-form'></form>", None).is_err());
        assert!(parse("<html></html>", None).is_err());
        assert!(parse("<div class='no-results'></div>", None).unwrap().is_empty());
        assert!(search_url("x", Some("wrong/path"), false).is_err());
        let url = search_url("C++ & rust", Some("/r/Rust"), false).unwrap();
        assert_eq!(url.query_pairs().next().unwrap().1, "site:reddit.com/r/Rust C++ & rust");
    }
}

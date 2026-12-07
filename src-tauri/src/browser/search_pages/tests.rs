use super::*;

const PRIMARY: &str = "https://www.reddit.com/r/rust/search/?q=rust+async&restrict_sr=on&sort=new&t=week";
const DISCOVERY: &str = "https://www.reddit.com/r/rust/search/?q=rust&restrict_sr=on&sort=new&t=week";
const NEXT: &str = "/svc/shreddit/r/rust/search/?q=rust+async&sort=new&t=week&cursor=next";
const LAST: &str = "/svc/shreddit/r/rust/search/?q=rust+async&sort=new&t=week&cursor=last";
const EXTRA: &str = "/svc/shreddit/r/rust/search/?q=rust&sort=new&t=week&cursor=extra";

fn card(id: &str) -> String {
    format!(r#"<div data-testid="search-sdui-post"><a data-testid="post-title-text" href="/r/rust/comments/{id}/story/">Result {id}</a></div>"#)
}

fn marker(route: &str) -> String {
    let src = route.replace('&', "&amp;");
    format!(r#"<faceplate-partial src="{src}"></faceplate-partial>"#)
}

fn captured(url: &str, generation: u64, html: &str) -> CapturedResponse {
    CapturedResponse {
        generation,
        url: url.into(),
        encoding: "identity".into(),
        bytes: html.as_bytes().to_vec(),
    }
}

fn first(scope: &str, id: &str, next: Option<&str>) -> FirstSearchPage {
    let html = format!("{}{}", card(id), next.map(marker).unwrap_or_default());
    let page = reddit_html::parse(captured(scope, 1, &html)).unwrap();
    let mut progress = Progress {
        page_scope: scope.into(),
        ..Progress::default()
    };
    progress.set_first_search_target(&page.url.parse().unwrap(), page.more_url.as_deref());
    FirstSearchPage {
        ids: page.threads.into_iter().map(|thread| thread.id).collect(),
        next: progress.search_first,
    }
}

fn active(request: &SearchRequest, generation: u64) -> Mutex<Progress> {
    Mutex::new(Progress {
        generation,
        url: request.target.to_string(),
        search_fragment: Some(SearchCapture::new(request.clone())),
        ..Progress::default()
    })
}

fn staged(request: &SearchRequest, generation: u64, html: &str) -> Mutex<Progress> {
    let progress = active(request, generation);
    assert!(stage_fragment(
        &progress,
        captured(request.target.as_str(), generation, html),
    ));
    progress
}

// Model teardown without a native window using the real staging/retirement
// transitions. A staged fragment alone is not eligible for commit.
fn retire(
    progress: Mutex<Progress>,
    now: Instant,
    deadline: Instant,
    cleanup: Result<(), String>,
) -> Result<PageCapture, String> {
    let mut progress = progress.into_inner().unwrap();
    let generation = progress.generation;
    let status = progress.search_fragment_status(generation, now, deadline);
    progress.url.clear();
    let result = status.and_then(|done| {
        if done {
            cleanup
        } else {
            Err("Mock worker still waiting".into())
        }
    });
    progress.finish_search_fragment(generation, result)
}

fn issue(pages: &mut SearchPages, now: Instant) -> String {
    pages
        .issue(PRIMARY, first(PRIMARY, "first", Some(NEXT)), now)
        .unwrap()
        .unwrap()
        .cursor
        .unwrap()
}

#[test]
fn primary_owns_pagination_even_after_smart_discovery() {
    let now = Instant::now();
    let mut pages = SearchPages::default();
    let mut primary = first(PRIMARY, "first", Some(NEXT));
    let supplement = first(DISCOVERY, "extra", Some(EXTRA));
    assert_eq!(supplement.next.as_ref().unwrap().route(), EXTRA);
    primary.append_discovery(supplement);
    assert_eq!(primary.ids, ["t3_first", "t3_extra"]);
    let state = pages.issue(PRIMARY, primary, now).unwrap().unwrap();
    let wire = serde_json::to_value(&state).unwrap();
    let token = state.cursor.unwrap();
    let cursor = pages.lookup(PRIMARY, &token, now).unwrap();
    assert_eq!(cursor.request.route(), NEXT);
    assert!(cursor.seen.contains(&seen_id("t3_extra")));
    assert_eq!(wire, serde_json::json!({"cursor": &token, "exhausted": false}));
    assert_eq!(token.len(), 32);

    pages.invalidate(PRIMARY);
    let mut without_target = first(PRIMARY, "first", None);
    without_target.append_discovery(first(DISCOVERY, "extra", Some(EXTRA)));
    assert!(pages.issue(PRIMARY, without_target, now).unwrap().is_none());
    assert!(pages.lookup(PRIMARY, &token, now).is_err());

    let mut redirected = Progress {
        page_scope: PRIMARY.into(),
        ..Progress::default()
    };
    redirected.set_first_search_target(&DISCOVERY.parse().unwrap(), Some(EXTRA));
    assert!(redirected.search_first.is_none());
}

#[test]
fn opaque_tokens_are_scope_bound_and_expire() {
    let now = Instant::now();
    let mut pages = SearchPages::default();
    let token = issue(&mut pages, now);
    let equivalent: Url = "https://www.reddit.com/r/RUST/search?t=week&q=rust%20async&sort=new&restrict_sr=on"
        .parse()
        .unwrap();
    assert_eq!(canonical_scope(&equivalent).unwrap(), PRIMARY);
    assert!(pages.lookup(PRIMARY, "https://www.reddit.com/search/", now).is_err());
    for scope in [
        DISCOVERY.to_owned(),
        PRIMARY.replace("sort=new", "sort=top"),
        PRIMARY.replace("t=week", "t=all"),
        PRIMARY.replace("/rust/", "/go/"),
    ] {
        assert!(pages.lookup(&scope, &token, now).is_err());
    }
    assert!(pages.lookup(PRIMARY, &token, now + TOKEN_TTL).is_err());
    pages.invalidate(DISCOVERY);
    assert!(pages.lookup(PRIMARY, &token, now).is_ok());
}

#[test]
fn stages_only_the_exact_target_in_the_active_generation() {
    let now = Instant::now();
    let request = SearchRequest::from_marker(&PRIMARY.parse().unwrap(), NEXT).unwrap();
    let progress = active(&request, 3);
    let exact = request.target.as_str();
    let wrong = [
        PRIMARY.to_owned(),
        format!("{ORIGIN}{LAST}"),
        format!("{ORIGIN}{EXTRA}"),
        exact.replace("q=rust+async", "q=rust%20async"),
        exact.replace("www.reddit.com", "old.reddit.com"),
        format!("{exact}#fragment"),
        format!("{}{exact}", " ".repeat(MAX_SEARCH_TARGET_BYTES)),
    ];
    for url in wrong {
        assert!(!stage_fragment(&progress, captured(&url, 3, &card("wrong"))));
    }
    assert!(!stage_fragment(&progress, captured(exact, 2, &card("stale"))));
    assert!(!stage_fragment(
        &progress,
        captured(exact, 3, r#"<form><input name="js_challenge"></form>"#),
    ));
    assert!(!progress
        .lock()
        .unwrap()
        .search_fragment_status(3, now, now + TOKEN_TTL)
        .unwrap());
    assert!(stage_fragment(&progress, captured(exact, 3, &card("right"))));
    assert!(!stage_fragment(&progress, captured(exact, 3, &card("late"))));
    let page = retire(progress, now, now + TOKEN_TTL, Ok(())).unwrap();
    assert_eq!(page.threads[0].id, "t3_right");

    let mut progress = active(&request, 4).into_inner().unwrap();
    assert_eq!(progress.search_fragment_navigation(&request.target), Some(true));
    let redirect = format!("{ORIGIN}{LAST}").parse().unwrap();
    assert_eq!(progress.search_fragment_navigation(&redirect), Some(false));
    assert!(progress.search_fragment_status(4, now, now + TOKEN_TTL).is_err());
}

#[test]
fn failed_attempts_can_retry_the_same_token_and_target() {
    let now = Instant::now();
    let deadline = now + TOKEN_TTL;
    let mut pages = SearchPages::default();
    let token = issue(&mut pages, now);
    let request = pages.lookup(PRIMARY, &token, now).unwrap().request.clone();
    let html = format!("{}{}", card("next"), marker(LAST));

    let timeout = retire(staged(&request, 1, &html), now, now, Ok(()));
    let transport = staged(&request, 2, &html);
    // Failures recorded while the worker is closing must also reject the page.
    let mut transport = transport.into_inner().unwrap();
    assert!(transport.search_fragment_status(2, now, deadline).unwrap());
    transport.error = Some("Mock transport failure".into());
    transport.url.clear();
    let transport = transport.finish_search_fragment(2, Ok(()));
    let teardown = retire(
        staged(&request, 3, &html),
        now,
        deadline,
        Err("Mock teardown failure".into()),
    );
    let oversized: String = (0..26).map(|id| card(&id.to_string())).collect();
    let parse = retire(staged(&request, 4, &oversized), now, deadline, Ok(()));

    for (failure, message) in [
        (timeout, TIMEOUT),
        (transport, "Mock transport failure"),
        (teardown, "Mock teardown failure"),
        (parse, "25-post"),
    ] {
        let error = pages
            .advance(
                PRIMARY,
                &token,
                &request,
                failure,
                |_| panic!("failed acquisition committed"),
                now,
            )
            .unwrap_err();
        assert!(error.contains(message), "{error}");
        assert!(pages.lookup(PRIMARY, &token, now).unwrap().request == request);
    }

    let failed_commit = pages.advance(
        PRIMARY,
        &token,
        &request,
        retire(staged(&request, 5, &html), now, deadline, Ok(())),
        |_| Err("Mock cache failure".into()),
        now,
    );
    assert_eq!(failed_commit.unwrap_err(), "Mock cache failure");
    assert!(pages.lookup(PRIMARY, &token, now).unwrap().request == request);

    let success = pages
        .advance(
            PRIMARY,
            &token,
            &request,
            retire(staged(&request, 6, &html), now, deadline, Ok(())),
            |page| {
                assert_eq!(page.threads[0].id, "t3_next");
                Ok(())
            },
            now,
        )
        .unwrap();
    assert_eq!(success.posts[0].id, "t3_next");
    let next_token = success.search_page.cursor.unwrap();
    assert_ne!(token, next_token);
    assert!(pages.lookup(PRIMARY, &token, now).is_err());
    assert_eq!(pages.lookup(PRIMARY, &next_token, now).unwrap().request.route(), LAST);
}

#[test]
fn duplicate_only_pages_can_advance_and_terminal_pages_retire_the_token() {
    for next in [None, Some(LAST)] {
        let now = Instant::now();
        let deadline = now + TOKEN_TTL;
        let mut pages = SearchPages::default();
        let token = issue(&mut pages, now);
        let request = pages.lookup(PRIMARY, &token, now).unwrap().request.clone();
        let html = format!("{}{}", card("first"), next.map(marker).unwrap_or_default());
        let response = pages
            .advance(
                PRIMARY,
                &token,
                &request,
                retire(staged(&request, 1, &html), now, deadline, Ok(())),
                |_| panic!("duplicate-only page should not rewrite existing rows"),
                now,
            )
            .unwrap();
        assert!(response.posts.is_empty());
        assert_eq!(response.search_page.exhausted, next.is_none());
        assert_eq!(response.search_page.cursor.is_none(), next.is_none());
        assert!(pages.lookup(PRIMARY, &token, now).is_err());

        if let Some(token) = response.search_page.cursor {
            let request = pages.lookup(PRIMARY, &token, now).unwrap().request.clone();
            let html = ["last", "first", "other", "last"].map(card).concat();
            let response = pages
                .advance(
                    PRIMARY,
                    &token,
                    &request,
                    retire(staged(&request, 2, &html), now, deadline, Ok(())),
                    |_| Ok(()),
                    now,
                )
                .unwrap();
            let ids: Vec<_> = response.posts.iter().map(|post| post.id.as_str()).collect();
            assert_eq!(ids, ["t3_last", "t3_other"]);
            assert!(response.search_page.exhausted);
            assert!(response.search_page.cursor.is_none());
            assert!(pages.lookup(PRIMARY, &token, now).is_err());
        }
    }
}

#[test]
fn a_decoded_cursor_loop_does_not_advance_the_token() {
    let now = Instant::now();
    let deadline = now + TOKEN_TTL;
    let mut pages = SearchPages::default();
    let token = issue(&mut pages, now);
    let request = pages.lookup(PRIMARY, &token, now).unwrap().request.clone();
    let html = format!("{}{}", card("first"), marker(LAST));
    let token = pages
        .advance(
            PRIMARY,
            &token,
            &request,
            retire(staged(&request, 1, &html), now, deadline, Ok(())),
            |_| Ok(()),
            now,
        )
        .unwrap()
        .search_page
        .cursor
        .unwrap();
    let request = pages.lookup(PRIMARY, &token, now).unwrap().request.clone();
    let equivalent = NEXT.replace("cursor=next", "cursor=%6Eext");
    let html = format!("{}{}", card("last"), marker(&equivalent));
    let error = pages
        .advance(
            PRIMARY,
            &token,
            &request,
            retire(staged(&request, 2, &html), now, deadline, Ok(())),
            |_| panic!("cyclic page committed"),
            now,
        )
        .unwrap_err();
    assert!(error.contains("repeated"));
    assert!(pages.lookup(PRIMARY, &token, now).unwrap().request == request);
}

#[test]
fn paging_exhausts_at_the_fragment_limit_even_with_a_new_marker() {
    let now = Instant::now();
    let mut pages = SearchPages::default();
    let mut token = issue(&mut pages, now);
    for index in 1..=MAX_FRAGMENTS {
        let request = pages.lookup(PRIMARY, &token, now).unwrap().request.clone();
        let next = NEXT.replace("cursor=next", &format!("cursor=page{index}"));
        let html = format!("{}{}", card("first"), marker(&next));
        let page = retire(staged(&request, index as u64, &html), now, now + TOKEN_TTL, Ok(()));
        let state = pages
            .advance(PRIMARY, &token, &request, page, |_| Ok(()), now)
            .unwrap()
            .search_page;
        assert!(pages.lookup(PRIMARY, &token, now).is_err());
        assert_eq!(state.exhausted, index == MAX_FRAGMENTS);
        if state.exhausted {
            assert!(state.cursor.is_none());
        } else {
            token = state.cursor.unwrap();
        }
    }
}

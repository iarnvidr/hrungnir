use super::*;
use reddit_offline::{desktop::PAYLOAD_BUDGET, Cache, Thread};
use std::path::PathBuf;

const GENERATION: u64 = 7;
const POST: &str = "t3_a1";
const FOCUS: &str = "t1_focus";
const TARGET: &str = "https://www.reddit.com/r/soccer/comments/a1/comment/focus";
const DETAIL: &str = "https://www.reddit.com/r/soccer/comments/a1/cached_slug/";
const DETAIL_HTML: &str = concat!(
    r#"<shreddit-post id="t3_a1" post-title="Cached title" permalink="/r/soccer/comments/a1/cached_slug/" comment-count="999"><div slot="text-body"><p class="md">Cached body</p></div><div slot="post-media-container"><video src="https://v.redd.it/example/DASH_720.mp4"></video></div></shreddit-post>"#,
    r#"<shreddit-comment thingid="t1_focus" postid="t3_a1" parentid="t3_a1" permalink="/r/soccer/comments/a1/comment/focus"><div slot="comment">Cached focus</div></shreddit-comment>"#,
);
const MARKER: &str = r#"<shreddit-comment thingid="t1_focus" postid="t3_a1" parentid="t3_a1"></shreddit-comment>"#;
const CHILD: &str = r#"<shreddit-comment thingid="t1_child" postid="t3_a1" parentid="t1_focus" permalink="/r/soccer/comments/a1/comment/child"><div slot="comment">branchneedle</div></shreddit-comment>"#;

struct Fixture {
    dir: PathBuf,
    store: DesktopStore,
    original: Thread,
}

impl Fixture {
    fn new() -> Self {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "hrungnir-focused-{:016x}",
            u64::from_ne_bytes(random)
        ));
        std::fs::create_dir(&dir).unwrap();
        let store = DesktopStore::new(dir.join("cache.sqlite"));
        let seed: Thread = serde_json::from_value(serde_json::json!({
            "id": POST, "subreddit": "soccer", "title": "Cached title", "body": "Cached body",
            "captured_at": (reddit_offline::diagnostics::now_ms() / 1000) - 60,
            "comments": [
                {"id": FOCUS, "parent_id": POST, "body": "Cached focus"},
                {"id": "t1_known", "parent_id": FOCUS, "body": "Keep the cached reply"},
                {"id": "t1_other", "parent_id": POST, "body": "Other branch"}
            ],
            "missing": ["t1_child", "t1_unknown"], "comment_count": 999,
            "source": "proxy", "comments_status": "partial_proxy",
            "permalink": "https://old.reddit.com/r/soccer/comments/a1/cached_slug/?sort=top#saved",
            "media_urls": ["https://v.redd.it/example/DASH_720.mp4"]
        }))
        .unwrap();
        let mut cache = Cache::open(store.path()).unwrap();
        cache.import(&seed, PAYLOAD_BUDGET).unwrap();
        assert!(FocusedCommentRequest::from_cache(&store, POST.into(), FOCUS.into()).is_err());
        store.capture_native_page(reddit_offline::reddit_html::parse_native(
            captured(DETAIL, DETAIL_HTML),
        ).unwrap()).unwrap();
        let original = cache.read(POST).unwrap().unwrap();
        cache.save_position(POST, FOCUS).unwrap();
        Self {
            dir,
            store,
            original,
        }
    }

    fn request(&self, post: &str, focus: &str) -> Result<FocusedCommentRequest, String> {
        FocusedCommentRequest::from_cache(&self.store, post.into(), focus.into())
    }

    fn progress(&self) -> Progress {
        let request = self.request(POST, FOCUS).unwrap();
        assert_eq!(request.url(), TARGET);
        Progress {
            generation: GENERATION,
            url: request.url().to_owned(),
            focused: Some(FocusedCapture {
                request,
                comments: None,
            }),
            ..Progress::default()
        }
    }

    fn cache(&self) -> Cache {
        Cache::open(self.store.path()).unwrap()
    }

    fn cached(&self) -> Thread {
        self.cache().read(POST).unwrap().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn captured(url: &str, html: &str) -> CapturedResponse {
    CapturedResponse {
        generation: GENERATION,
        url: url.into(),
        encoding: "identity".into(),
        bytes: html.as_bytes().to_vec(),
    }
}

fn parse(progress: &Progress, response: CapturedResponse) -> Result<Option<Vec<Comment>>, String> {
    progress
        .focused
        .as_ref()
        .unwrap()
        .request
        .parse_capture(response)
}

fn complete(fixture: &Fixture, mut progress: Progress) -> CommentPageResponse {
    let request = progress.focused.as_ref().unwrap().request.clone();
    assert!(progress.finish_focused_capture(Ok(())).is_err());
    assert_eq!(fixture.cached(), fixture.original);
    progress.url.clear(); // The worker has stopped and the generation is retired.
    let delta = progress.finish_focused_capture(Ok(())).unwrap();
    request.commit(&fixture.store, delta).unwrap()
}

fn navigate(progress: &Mutex<Progress>, url: &str) -> bool {
    progress
        .lock()
        .unwrap()
        .focused_navigation(&url.parse().unwrap())
        .unwrap()
}

fn assert_waiting(progress: &Mutex<Progress>, fixture: &Fixture) {
    let progress = progress.lock().unwrap();
    assert_eq!(progress.url, TARGET);
    assert!(progress.error.is_none());
    assert!(!progress.captured);
    assert!(progress.focused.as_ref().unwrap().comments.is_none());
    assert_eq!(fixture.cached(), fixture.original);
}

#[test]
fn focused_navigation_waits_for_verification_and_canonical_shell_then_captures_branch() {
    use FocusedCaptureOutcome::*;

    let fixture = Fixture::new();
    let progress = Mutex::new(fixture.progress());
    let request = progress.lock().unwrap().focused.as_ref().unwrap().request.clone();
    let receive = |url: &str, html: &str| {
        receive_focused_capture(&progress, &request, captured(url, html))
    };

    assert!(navigate(&progress, TARGET));
    assert_eq!(
        receive(TARGET, r#"<form><input name="js_challenge"></form>"#),
        Waiting
    );
    assert_waiting(&progress, &fixture);

    // Model the browser's own follow-up requests, not a verification bypass.
    let verified = format!("{TARGET}?solution=1&jsc_token=mock");
    assert!(navigate(&progress, &verified));
    let updater = format!(r#"<div id="canonical-url-updater" value="{TARGET}/"></div>"#);
    assert_eq!(receive(&verified, &updater), Waiting);
    assert_waiting(&progress, &fixture);

    let canonical = format!("{TARGET}/");
    assert!(navigate(&progress, &format!("{canonical}#comment-thing")));
    let html = format!("{updater}{MARKER}{CHILD}");
    assert_eq!(receive(&canonical, &html), Complete);
    let result = complete(&fixture, progress.into_inner().unwrap());
    assert_eq!(result.added, 1);
    assert_eq!(result.thread.comments.last().unwrap().id, "t1_child");
    assert_eq!(result.thread, fixture.cached());
}

#[test]
fn focused_shell_does_not_authorize_another_route_or_query() {
    use FocusedCaptureOutcome::*;

    for other in [
        "https://www.reddit.com/r/soccer/comments/a1/cached_slug/focus/".into(),
        format!("{TARGET}?sort=top&solution=1"),
        TARGET.replace("/focus", "/other"),
    ] {
        let fixture = Fixture::new();
        let progress = Mutex::new(fixture.progress());
        let request = progress.lock().unwrap().focused.as_ref().unwrap().request.clone();
        let receive = |url: &str, html: &str| {
            receive_focused_capture(&progress, &request, captured(url, html))
        };
        let updater = format!(r#"<div id="canonical-url-updater" value="{other}"></div>"#);
        let html = format!("{MARKER}{CHILD}");

        assert!(navigate(&progress, TARGET));
        assert_eq!(receive(&other, &updater), Ignored);
        assert_eq!(receive(TARGET, &updater), Waiting);
        assert_eq!(receive(&other, &html), Ignored);
        assert_waiting(&progress, &fixture);
        assert!(!navigate(&progress, &other));
        assert_eq!(receive(TARGET, &html), Ignored);
        let mut progress = progress.into_inner().unwrap();
        progress.url.clear();
        assert_eq!(
            progress.finish_focused_capture(Ok(())).unwrap_err(),
            "Reddit navigated outside the requested comment branch"
        );
        assert_eq!(fixture.cached(), fixture.original);
    }
}

#[test]
fn full_branch_capture_appends_only_its_parsed_delta_and_updates_search() {
    let fixture = Fixture::new();
    let mut progress = fixture.progress();
    let challenge = parse(
        &progress,
        captured(TARGET, r#"<form><input name="js_challenge"></form>"#),
    )
    .unwrap_err();
    assert!(reddit_offline::reddit_html::is_interim(&challenge));
    let known = CHILD
        .replace("t1_child", "t1_known")
        .replace("branchneedle", "do not overwrite");
    let unrelated = CHILD
        .replace("t1_child", "t1_unrelated")
        .replace("t1_focus", "t1_other");
    let delta = parse(
        &progress,
        captured(
            &format!("{TARGET}/?solution=1&jsc_token=verification"),
            &format!("{MARKER}{known}{unrelated}{CHILD}"),
        ),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        progress.apply_focused_capture(GENERATION, Ok(Some(delta))),
        FocusedCaptureOutcome::Complete
    );
    let response = complete(&fixture, progress);
    assert_eq!(response.added, 1);
    let cached = fixture.cached();
    assert_eq!(response.thread, cached);
    assert!(cached.captured_at >= fixture.original.captured_at);
    assert!(fixture.request(POST, "t1_child").is_err());
    assert!(fixture.request(POST, FOCUS).is_ok());
    let before = fixture.original.comments.len();
    assert_eq!(cached.comments.len(), before + 1);
    assert_eq!(&cached.comments[..before], fixture.original.comments.as_slice());
    assert_eq!(cached.comments[before].id, "t1_child");
    assert_eq!(cached.comments[before].parent_id, FOCUS);
    assert_eq!(cached.missing, vec![String::from("t1_unknown")]);
    assert_eq!(cached.comment_count, fixture.original.comment_count);
    assert_eq!(cached.comments_status, fixture.original.comments_status);
    assert_eq!(cached.body, fixture.original.body);
    assert_eq!(cached.permalink, fixture.original.permalink);
    assert_eq!(cached.media_urls, fixture.original.media_urls);
    let cache = fixture.cache();
    assert_eq!(cache.position().unwrap(), Some((POST.into(), FOCUS.into())));
    let hits = cache.search("branchneedle", None, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].comment_id.as_deref(), Some("t1_child"));
}

#[test]
fn empty_and_duplicate_only_deltas_succeed_without_altering_discussion() {
    let reply = CHILD.replace("t1_child", "t1_known");
    let duplicate_only = format!("{MARKER}{reply}");
    for (html, delta_len) in [(MARKER, 0), (duplicate_only.as_str(), 1)] {
        let fixture = Fixture::new();
        let mut progress = fixture.progress();
        let delta = parse(&progress, captured(TARGET, html)).unwrap().unwrap();
        assert_eq!(delta.len(), delta_len);
        assert_eq!(
            progress.apply_focused_capture(GENERATION, Ok(Some(delta))),
            FocusedCaptureOutcome::Complete
        );
        let response = complete(&fixture, progress);
        assert_eq!(response.added, 0);
        let mut cached = fixture.cached();
        assert_eq!(response.thread, cached);
        assert!(cached.captured_at >= fixture.original.captured_at);
        cached.captured_at = fixture.original.captured_at;
        assert_eq!(cached, fixture.original);
    }
}

#[test]
fn unrelated_captures_and_bad_branch_markup_cannot_supply_a_delta() {
    let fixture = Fixture::new();
    let progress = fixture.progress();
    let html = format!("{MARKER}{CHILD}");
    for url in [
        TARGET.replace("/soccer/", "/tennis/"),
        TARGET.replace("/a1/", "/a2/"),
        TARGET.replace("/focus", "/other"),
        TARGET.replace("www.reddit.com", "example.org"),
        TARGET.replace("www.reddit.com", "@www.reddit.com"),
        format!("{TARGET}?sort=top"),
        "https://www.reddit.com/r/soccer/comments/a1/cached_slug/".into(),
        "https://www.reddit.com/svc/shreddit/community-more-posts/hot?name=soccer".into(),
    ] {
        assert!(
            parse(&progress, captured(&url, &html)).unwrap().is_none(),
            "{url}"
        );
    }
    let conflicting_child = CHILD.replace("parentid=\"t1_focus\"", "parentid=\"t1_other\"");
    let conflicting = format!("{html}{conflicting_child}");
    let wrong_post = html.replace(POST, "t3_a2");
    let updater = r#"<div id="canonical-url-updater"></div>"#;
    let post_with_updater = format!("<shreddit-post></shreddit-post>{updater}");
    let wrong_post_with_updater = format!("{wrong_post}{updater}");
    for bad_html in [
        CHILD,
        conflicting.as_str(),
        wrong_post.as_str(),
        &post_with_updater,
        &wrong_post_with_updater,
        "<html><body></body></html>",
    ] {
        let error = parse(&progress, captured(TARGET, bad_html)).unwrap_err();
        assert!(!reddit_offline::reddit_html::is_interim(&error), "{error}");
    }
    let request = progress.focused.as_ref().unwrap().request.clone();
    let progress = Mutex::new(progress);
    let outcome = receive_focused_capture(
        &progress,
        &request,
        captured(TARGET, &wrong_post_with_updater),
    );
    let FocusedCaptureOutcome::Failed(error) = outcome else {
        panic!("expected a terminal parse failure, got {outcome:?}");
    };
    let progress = progress.into_inner().unwrap();
    assert_eq!(progress.error.as_deref(), Some(error.as_str()));
    assert!(!progress.captured);
    assert_eq!(fixture.cached(), fixture.original);
    assert!(fixture.cache().search("branchneedle", None, 10).unwrap().is_empty());
}

#[test]
fn stale_captures_and_transport_failures_discard_staged_comments() {
    let fixture = Fixture::new();
    let mut retired = fixture.progress();
    retired.url.clear();
    assert_eq!(
        retired.apply_focused_capture(GENERATION, Ok(Some(Vec::new()))),
        FocusedCaptureOutcome::Ignored
    );
    assert!(retired.finish_focused_capture(Ok(())).is_err());

    let navigation_error = "Reddit navigated outside the requested comment branch";
    for failure in ["timeout", "teardown", navigation_error] {
        let mut progress = fixture.progress();
        let delta = parse(&progress, captured(TARGET, &format!("{MARKER}{CHILD}")))
            .unwrap()
            .unwrap();
        assert_eq!(
            progress.apply_focused_capture(GENERATION - 1, Ok(Some(delta.clone()))),
            FocusedCaptureOutcome::Ignored
        );
        assert_eq!(
            progress.apply_focused_capture(GENERATION, Ok(Some(delta))),
            FocusedCaptureOutcome::Complete
        );
        assert_eq!(
            progress.apply_focused_capture(GENERATION, Ok(Some(Vec::new()))),
            FocusedCaptureOutcome::Ignored
        );
        let result = if failure == navigation_error {
            let outside = TARGET.replace("/focus", "/other").parse().unwrap();
            assert_eq!(progress.focused_navigation(&outside), Some(false));
            Ok(())
        } else {
            Err(failure.into())
        };
        progress.url.clear();
        assert_eq!(progress.finish_focused_capture(result).unwrap_err(), failure);
        assert!(progress.focused.is_none());
        assert_eq!(fixture.cached(), fixture.original);
    }
}

#[test]
fn preflight_requires_valid_cached_ids() {
    let fixture = Fixture::new();
    for (post, focus) in [
        ("t3_a2", FOCUS),
        ("/r/soccer/", FOCUS),
        (POST, "t1_unknown"), // A known missing ID is not a cached comment.
        (POST, "t1_other"),   // A retained but unwitnessed owner is not eligible.
        (POST, "t1_"),
        (POST, "t1_a/b"),
        (POST, "t1_abcdefghijklmnopqrstuvwxyz1234"),
    ] {
        assert!(fixture.request(post, focus).is_err(), "{post}: {focus}");
    }
    assert_eq!(fixture.cached(), fixture.original);
}

#[test]
fn merge_rechecks_eligibility_and_ancestry_after_acquisition() {
    for (change, expected_error) in [
        ("permalink", "does not match"),
        ("keep-forever", "keep-forever"),
        ("same import", "observation changed"),
        ("same detail", "observation changed"),
        ("delete and detail", "observation changed"),
        ("parent", "changes a cached comment parent"),
    ] {
        let mut fixture = Fixture::new();
        let mut progress = fixture.progress();
        let request = progress.focused.as_ref().unwrap().request.clone();
        let delta = parse(&progress, captured(TARGET, &format!("{MARKER}{CHILD}")))
            .unwrap()
            .unwrap();
        assert_eq!(
            progress.apply_focused_capture(GENERATION, Ok(Some(delta))),
            FocusedCaptureOutcome::Complete
        );

        let mut cache = fixture.cache();
        // Simulate a concurrent cache writer after preflight.
        match change {
            "permalink" => {
                fixture.original.permalink =
                    Some("https://www.reddit.com/r/soccer/comments/a1/new_slug/".into());
            }
            "keep-forever" => {
                cache.save_item(POST, "post", "Saved", true).unwrap();
            }
            "parent" => {
                // Model a core delta that does not change provenance. The
                // staged native delta must still reject conflicting ancestry.
                fixture.store.merge_comment_page(
                    POST, DETAIL, "t1_other", vec![Comment {
                        id: "t1_child".into(),
                        parent_id: "t1_other".into(),
                        body: "Cached in another branch".into(),
                        ..Comment::default()
                    }],
                ).unwrap();
            }
            "same import" => {},
            "same detail" | "delete and detail" => {
                if change == "delete and detail" {
                    cache.prune(i64::MAX).unwrap();
                    assert!(fixture.request(POST, FOCUS).is_err());
                }
                fixture.store.capture_native_page(reddit_offline::reddit_html::parse_native(
                    captured(DETAIL, DETAIL_HTML),
                ).unwrap()).unwrap();
                assert!(fixture.request(POST, FOCUS).is_ok());
            }
            _ => unreachable!(),
        }
        if matches!(change, "permalink" | "same import") {
            cache.import(&fixture.original, PAYLOAD_BUDGET).unwrap();
        }
        let before = fixture.cached();
        progress.url.clear();
        let delta = progress.finish_focused_capture(Ok(())).unwrap();
        let error = request.commit(&fixture.store, delta).unwrap_err();
        assert!(error.contains(expected_error), "{change}: {error}");
        assert_eq!(fixture.cached(), before);
        assert!(cache.search("branchneedle", None, 10).unwrap().is_empty());
    }
}

#[test]
fn native_detail_rejects_matching_capture_after_success_before_teardown() {
    let capture = reddit_offline::reddit_html::parse_native(captured(DETAIL, DETAIL_HTML)).unwrap();
    let mut progress = Progress {
        generation: GENERATION,
        url: DETAIL.into(),
        captured: true,
        ..Progress::default()
    };
    assert!(progress.accepts_native_page(&capture, false));
    assert_eq!(progress.complete_acquisition_if_ready(Instant::now()), Some(Ok(())));
    assert_eq!(progress.generation, capture.generation());
    assert_eq!(progress.url, capture.page().url);
    assert!(progress.error.is_none());
    assert!(!progress.accepts_native_page(&capture, false));
}

#[test]
fn native_listing_fragment_cannot_replace_detail_before_terminal_success() {
    let fixture = Fixture::new();
    let progress = Mutex::new(Progress {
        generation: GENERATION,
        url: DETAIL.into(),
        page_scope: DETAIL.into(),
        ..Progress::default()
    });
    let mut progress = progress.lock().unwrap();
    let detail = reddit_offline::reddit_html::parse_native(captured(DETAIL, DETAIL_HTML)).unwrap();
    assert!(reddit_offline::browsing::comments_ready(&detail.page().threads[0]));
    progress.commit_native_page(&fixture.store, detail, false).unwrap();
    progress.captured = true;
    let before = fixture.cached();
    let request = fixture.request(POST, FOCUS).unwrap();

    let fragment = reddit_offline::reddit_html::parse_native_listing_partial(
        captured(
            "https://www.reddit.com/svc/shreddit/community-more-posts/hot?name=soccer&after=t3_a0",
            r#"<shreddit-post id="t3_a1" post-title="Listing summary" permalink="/r/soccer/comments/a1/cached_slug/"></shreddit-post>"#,
        ),
        &progress.url,
        26,
    )
    .unwrap();
    assert_eq!(fragment.page().url, progress.url);
    assert_eq!(fragment.page().threads[0].id, POST);
    assert!(fragment.page().threads[0].comments.is_empty());
    // The existing gate would allow this write while terminal success is pending.
    assert!(progress.accepts_native_page(&fragment, false));
    progress.page_scope = "https://www.reddit.com/r/soccer/hot/".into();
    assert!(!progress.accepts_native_page(&fragment, true)); // Listing redirected to detail.
    progress.page_scope = DETAIL.into();
    assert_eq!(
        progress.commit_native_page(&fixture.store, fragment, true).unwrap_err(),
        "Expired acquisition request"
    );
    assert_eq!(fixture.cached(), before);
    assert_eq!(fixture.request(POST, FOCUS).unwrap().url(), TARGET);
    assert_eq!(progress.complete_acquisition_if_ready(Instant::now()), Some(Ok(())));
    drop(progress);

    // The pre-rejection ticket still names the very same observation revision.
    let delta = request
        .parse_capture(captured(TARGET, &format!("{MARKER}{CHILD}")))
        .unwrap()
        .unwrap();
    assert_eq!(request.commit(&fixture.store, delta).unwrap().added, 1);
}

#[test]
fn document_failure_explains_only_the_matching_unresolved_acquisition() {
    let mut progress = Progress {
        generation: GENERATION,
        url: DETAIL.into(),
        ..Progress::default()
    };
    let path = "/r/soccer/comments/a1/cached_slug/";
    progress.note_document_failure(GENERATION - 1, path, "stale".into());
    progress.note_document_failure(GENERATION, "/r/soccer/", "unrelated".into());
    assert!(progress.document_failure.is_none());
    progress.note_document_failure(GENERATION, path, "HTTP 429".into());
    assert_eq!(progress.complete_acquisition_if_ready(Instant::now()), None);
    assert_eq!(progress.mark_acquisition_timeout(), "HTTP 429");

    let mut recovered = Progress {
        generation: GENERATION,
        url: DETAIL.into(),
        ..Progress::default()
    };
    recovered.note_document_failure(GENERATION, path, "HTTP 503".into());
    recovered.captured = true;
    assert_eq!(recovered.complete_acquisition_if_ready(Instant::now()), Some(Ok(())));
}

#[test]
fn native_listing_wait_distinguishes_a_received_page_from_a_missing_response() {
    let listing = "https://www.reddit.com/r/soccer/hot/";
    let cursor = "/svc/shreddit/community-more-posts/hot?name=soccer&after=t3_a0";
    let capture = reddit_offline::reddit_html::parse_native_listing_partial(
        captured(&format!("https://www.reddit.com{cursor}"), DETAIL_HTML),
        listing,
        26,
    )
    .unwrap();
    let now = Instant::now();
    let until = now + Duration::from_secs(6);
    for received in [true, false] {
        let mut progress = Progress {
            generation: GENERATION,
            url: listing.into(),
            page_scope: listing.into(),
            captured: true,
            requested_cursor: Some(cursor.into()),
            more_until: Some(until),
            ..Progress::default()
        };
        assert_eq!(progress.complete_acquisition_if_ready(now), None);
        let target = format!("https://www.reddit.com{cursor}");
        assert!(progress.awaits_listing_fragment(&target));
        assert!(!progress.awaits_listing_fragment(&target.replace("t3_a0", "t3_a1")));
        assert!(!progress.awaits_listing_fragment(&target.replace("soccer", "rust")));
        assert!(progress.accepts_native_page(&capture, true));
        progress.page_scope = DETAIL.into(); // A detail acquisition redirected to a listing.
        assert!(!progress.accepts_native_page(&capture, true));
        progress.page_scope = listing.into();
        if received {
            // A received terminal page can have no new IDs.
            progress.more_until = None;
            assert_eq!(progress.complete_acquisition_if_ready(until), Some(Ok(())));
        } else {
            assert_eq!(
                progress.complete_acquisition_if_ready(until),
                Some(Err(ACQUISITION_TIMEOUT.into()))
            );
            assert_eq!(progress.error.as_deref(), Some(ACQUISITION_TIMEOUT));
            assert_eq!(progress.requested_cursor.as_deref(), Some(cursor));
        }
        assert!(!progress.awaits_listing_fragment(&target));
        assert!(!progress.accepts_native_page(&capture, true));
    }
}

#[test]
fn native_detail_must_pass_current_url_generation_mode_and_error_checks_before_commit() {
    let fixture = Fixture::new();
    let capture = reddit_offline::reddit_html::parse_native(captured(DETAIL, DETAIL_HTML)).unwrap();
    let mut progress = Progress { generation: GENERATION, url: DETAIL.into(), ..Progress::default() };
    assert!(progress.accepts_native_page(&capture, false));
    // Teardown has not retired the generation or cleared the matching URL yet.
    assert_eq!(progress.mark_acquisition_timeout(), ACQUISITION_TIMEOUT);
    assert_eq!(progress.error.as_deref(), Some(ACQUISITION_TIMEOUT));
    assert_eq!(progress.generation, capture.generation());
    assert_eq!(progress.url, capture.page().url);
    assert!(!progress.accepts_native_page(&capture, false));
    progress.error = None;
    progress.generation += 1;
    assert!(!progress.accepts_native_page(&capture, false));
    progress.generation = GENERATION;
    progress.url = DETAIL.replace("cached_slug", "redirected");
    assert!(!progress.accepts_native_page(&capture, false));
    progress.url.clear();
    assert!(!progress.accepts_native_page(&capture, false));
    progress = fixture.progress();
    progress.url = DETAIL.into();
    assert!(!progress.accepts_native_page(&capture, false));
    progress.focused = None;
    let parent = "https://www.reddit.com/search/?q=rust".parse().unwrap();
    let request = SearchRequest::from_marker(
        &parent, "/svc/shreddit/search/?q=rust&sort=relevance&t=all&cursor=next",
    ).unwrap();
    progress.search_fragment = Some(SearchCapture::new(request));
    assert!(!progress.accepts_native_page(&capture, false));
    assert_eq!(fixture.cached(), fixture.original);
}

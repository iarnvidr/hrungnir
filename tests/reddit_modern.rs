use flate2::{write::GzEncoder, Compression};
use reddit_offline::{
    browsing, reddit_html, reddit_modern, response_capture::CapturedResponse, Comment,
};
use std::io::Write;

fn response(path: &str, html: &str) -> CapturedResponse {
    response_at(&format!("https://www.reddit.com{path}"), html)
}

fn response_at(url: &str, html: &str) -> CapturedResponse {
    CapturedResponse {
        generation: 0,
        url: url.to_owned(),
        encoding: String::new(),
        bytes: html.as_bytes().to_vec(),
    }
}

fn err_of(result: reddit_offline::Result<browsing::PageCapture>) -> String {
    match result {
        Ok(_) => panic!("expected the response to be rejected"),
        Err(error) => error.to_string(),
    }
}

// Shapes mirror the server-rendered markup Reddit serves to a logged-out browser.
fn post(id: &str, sub: &str, kind: &str, extra_attrs: &str, inner: &str) -> String {
    format!(
        r#"<article data-post-id="t3_{id}"><shreddit-post permalink="/r/{sub}/comments/{id}/story_{id}/" content-href="https://example.org/{id}" comment-count="7" id="t3_{id}" post-title="Story  {id}" post-type="{kind}" subreddit-name="{sub}" {extra_attrs}>
        <a slot="full-post-link" href="https://www.reddit.com/r/{sub}/comments/{id}/story_{id}/"></a>
        <shreddit-post-flair slot="post-flair"><a><span><div aria-label="Flair: news"> news </div></span></a></shreddit-post-flair>
        {inner}</shreddit-post></article>"#
    )
}

const MORE: &str = r#"<faceplate-partial slot="load-after" id="partial-more-posts-x" loading="programmatic" src="/svc/shreddit/community-more-posts/best/?after=abc%3D%3D&amp;t=DAY&amp;name=soccer&amp;adDistance=2"></faceplate-partial>"#;

#[test]
fn focused_comment_page_preserves_child_and_grandchild_ancestry() {
    let target = "https://www.reddit.com/r/soccer/comments/a1/comment/c1";
    let html = format!(r#"<shreddit-comment-tree post-id="t3_a1">
      <shreddit-comment thingid="t1_context" postid="t3_a1" parentid="t3_a1"><div slot="comment">context</div></shreddit-comment>
      <shreddit-comment thingid="t1_c1" postid="t3_a1" parentid="t1_context" permalink="/r/soccer/comments/a1/comment/c1"><div slot="comment">focus</div>
       <shreddit-comment thingid="t1_c2" postid="t3_a1" parentid="t1_c1" permalink="/r/soccer/comments/a1/comment/c2"><div slot="comment">child</div>
        <shreddit-comment thingid="t1_c3" postid="t3_a1" parentid="t1_c2" permalink="/r/soccer/comments/a1/comment/c3"><div slot="comment">grandchild</div></shreddit-comment>
       </shreddit-comment>
      </shreddit-comment>
      <shreddit-comment thingid="t1_sibling" postid="t3_a1" parentid="t1_context"><div slot="comment">sibling</div></shreddit-comment>
    </shreddit-comment-tree>"#);
    let delta = reddit_html::parse_focused_comment_page(response("/r/soccer/comments/a1/comment/c1", &html), "t3_a1", "t1_c1", target);
    let delta = delta.unwrap();
    let ancestry: Vec<_> = delta.iter().map(|comment| (comment.id.as_str(), comment.parent_id.as_str())).collect();
    assert_eq!(ancestry, [("t1_c2", "t1_c1"), ("t1_c3", "t1_c2")]);
}

const FOCUSED_TARGET: &str = "https://www.reddit.com/r/soccer/comments/a1/comment/focus";
const FOCUS_MARKER: &str = r#"<shreddit-comment thingid="t1_focus" postid="t3_a1" parentid="t3_a1"><div slot="comment">focus</div></shreddit-comment>"#;
const FOCUSED_CHILD: &str = r#"<shreddit-comment thingid="t1_child" postid="t3_a1" parentid="t1_focus"><div slot="comment">child</div></shreddit-comment>"#;
const CONTEXT_PARENT: &str = r#"<shreddit-comment thingid="t1_parent" postid="t3_a1" parentid="t3_a1"><div slot="comment">parent</div></shreddit-comment>"#;
const BODYLESS_FOCUS_WITH_CONTEXT: &str = r#"<shreddit-comment thingid="t1_focus" postid="t3_a1" parentid="t1_parent"></shreddit-comment>"#;

fn focused_page(capture: CapturedResponse, target: &str) -> reddit_offline::Result<Vec<Comment>> {
    reddit_html::parse_focused_comment_page(capture, "t3_a1", "t1_focus", target)
}

fn assert_focused_child(delta: &[Comment]) {
    assert_eq!(delta.len(), 1);
    assert_eq!(delta[0].id, "t1_child");
    assert_eq!(delta[0].parent_id, "t1_focus");
    assert_eq!(delta[0].body, "child");
}

#[test]
fn focused_comment_page_strips_url_fragments_in_shared_validation() {
    let html = format!("{FOCUS_MARKER}{FOCUSED_CHILD}");
    let target_with_fragment = format!("{FOCUSED_TARGET}#comment-thing");
    let delta = focused_page(
        response_at(FOCUSED_TARGET, &html),
        &target_with_fragment,
    )
    .unwrap();
    assert_focused_child(&delta);
}

#[test]
fn focused_comment_page_charges_body_budget_only_to_requested_branch() {
    let unrelated = (0..120)
        .map(|index| format!(
            r#"<shreddit-comment thingid="t1_other{index}" postid="t3_a1" parentid="t3_a1"><div slot="comment">{}</div></shreddit-comment>"#,
            "x".repeat(3000)
        ))
        .collect::<String>();
    let html = format!("{FOCUS_MARKER}{unrelated}{FOCUSED_CHILD}");
    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert_focused_child(&delta);
}

#[test]
fn focused_comment_page_budgets_the_parent_before_earlier_grandchildren() {
    let mut html = FOCUS_MARKER.to_owned();
    // A three-digit prefix plus this padding is 3000 bytes, not 3000 chars.
    let padding = format!("{}x", "é".repeat(1498));
    // In source order, the grandchildren alone can exhaust the budget before
    // the only direct reply is seen. Reverse ID order to check sibling order.
    for index in (0..117).rev() {
        html.push_str(&comment(
            &format!("grandchild{index:03}"),
            Some("t1_parent"),
            "alice",
            2,
            &format!("{index:03}{padding}"),
            "",
        ));
    }
    html.push_str(&comment("parent", Some("t1_focus"), "alice", 1, "parent", ""));

    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    let (parent, grandchildren) = delta.split_first().expect("branch must not be empty");
    assert_eq!(parent.id, "t1_parent");
    assert_eq!(parent.parent_id, "t1_focus");
    assert_eq!(parent.body, "parent");
    assert_eq!(grandchildren.len(), 116);
    for (reply, index) in grandchildren.iter().zip((1..117).rev()) {
        assert_eq!(reply.id, format!("t1_grandchild{index:03}"));
        assert_eq!(reply.parent_id, parent.id);
        assert_eq!(reply.body.len(), 3000);
    }
    assert!(delta.iter().map(|reply| reply.body.len()).sum::<usize>() <= 350_000);
}

#[test]
fn focused_comment_page_keeps_parent_when_its_descendants_exceed_the_budget() {
    let body = "x".repeat(3000);
    let mut html = comment("focus", None, "alice", 0, &body, "");
    // The focus is free. All 116 direct replies fit, but the nested replies
    // cannot spend the remaining budget before their common ancestor.
    html.push_str(&comment("greatgrandchild", Some("t1_grandchild"), "alice", 3, "short", ""));
    html.push_str(&comment("grandchild", Some("t1_parent"), "alice", 2, &body, ""));
    for index in 0..115 {
        html.push_str(&comment(
            &format!("reply{index}"),
            Some("t1_focus"),
            "alice",
            1,
            &body,
            "",
        ));
    }
    html.push_str(&comment("parent", Some("t1_focus"), "alice", 1, &body, ""));

    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert_eq!(delta.len(), 116);
    let (parent, earlier_replies) = delta.split_last().unwrap();
    for (index, reply) in earlier_replies.iter().enumerate() {
        assert_eq!(reply.id, format!("t1_reply{index}"));
        assert_eq!(reply.parent_id, "t1_focus");
    }
    assert_eq!(parent.id, "t1_parent");
    assert_eq!(parent.parent_id, "t1_focus");
    assert_eq!(
        delta.iter().map(|reply| reply.body.len()).sum::<usize>(),
        348_000
    );
}

#[test]
fn focused_comment_page_rejects_target_for_different_post_or_focus() {
    let html = format!("{FOCUS_MARKER}{FOCUSED_CHILD}");
    let valid = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert_focused_child(&valid);
    for target in [
        "https://www.reddit.com/r/soccer/comments/a2/comment/focus",
        "https://www.reddit.com/r/soccer/comments/a1/comment/other",
    ] {
        assert!(focused_page(response_at(target, &html), target).is_err(), "{target}");
    }
}

#[test]
fn focused_comment_page_rejects_wrong_scope_and_unusable_ancestry() {
    let html = format!("{FOCUS_MARKER}{FOCUSED_CHILD}");
    let valid = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert_focused_child(&valid);

    let wrong_scope = "https://www.reddit.com/r/tennis/comments/a1/comment/focus";
    assert!(focused_page(response_at(wrong_scope, &html), FOCUSED_TARGET).is_err());

    let missing_parent = FOCUSED_CHILD.replace("t1_focus", "t1_missing");
    let disconnected = format!("{FOCUS_MARKER}{missing_parent}");
    assert!(focused_page(response_at(FOCUSED_TARGET, &disconnected), FOCUSED_TARGET).is_err());

    assert!(focused_page(response_at(FOCUSED_TARGET, FOCUSED_CHILD), FOCUSED_TARGET).is_err());
}

#[test]
fn focused_comment_page_accepts_300_markers_but_rejects_301() {
    let mut html = format!("{FOCUS_MARKER}{FOCUSED_CHILD}");
    let extra_child = |index: usize| {
        format!(r#"<shreddit-comment thingid="t1_extra{index}" postid="t3_a1" parentid="t1_focus"><div slot="comment">extra</div></shreddit-comment>"#)
    };
    for index in 0..298 {
        html.push_str(&extra_child(index));
    }
    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert_eq!(delta.len(), 299); // 300 markers, including the focus itself.
    html.push_str(&extra_child(298));
    assert!(focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).is_err());
}

#[test]
fn focused_comment_page_preserves_parent_when_focus_has_no_body() {
    let bodyless_focus = FOCUS_MARKER.replace(r#"<div slot="comment">focus</div>"#, "");
    let html = format!("{bodyless_focus}{FOCUSED_CHILD}");
    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert_focused_child(&delta);
}

#[test]
fn focused_comment_page_with_context_parent_and_no_replies_returns_empty_delta() {
    let focus = FOCUS_MARKER.replace(r#"parentid="t3_a1""#, r#"parentid="t1_parent""#);
    let html = format!("{CONTEXT_PARENT}{focus}");
    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert!(delta.is_empty());
}

#[test]
fn focused_comment_page_with_bodyless_focus_and_context_parent_returns_empty_delta() {
    let html = format!("{CONTEXT_PARENT}{BODYLESS_FOCUS_WITH_CONTEXT}");
    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert!(delta.is_empty());
}

#[test]
fn focused_comment_page_follows_bodyless_context_ancestors() {
    let grandparent = comment("grandparent", None, "alice", 0, "context", "");
    let parent = r#"<shreddit-comment thingid="t1_parent" postid="t3_a1" parentid="t1_grandparent"></shreddit-comment>"#;
    let html = format!("{BODYLESS_FOCUS_WITH_CONTEXT}{parent}{grandparent}");
    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert!(delta.is_empty());
}

#[test]
fn focused_comment_page_rejects_an_unrelated_comment_on_an_empty_branch() {
    let sibling = comment("sibling", Some("t1_parent"), "alice", 1, "unrelated", "");
    let sibling_reply = r#"<shreddit-comment thingid="t1_other" postid="t3_a1" parentid="t1_sibling"></shreddit-comment>"#;
    let html = format!("{CONTEXT_PARENT}{BODYLESS_FOCUS_WITH_CONTEXT}{sibling}{sibling_reply}");
    let error = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap_err();
    assert!(error.to_string().contains("no usable descendants"));
}

#[test]
fn focused_comment_page_rejects_context_from_another_post() {
    let wrong_post = CONTEXT_PARENT.replace(r#"postid="t3_a1""#, r#"postid="t3_other""#);
    let html = format!("{wrong_post}{BODYLESS_FOCUS_WITH_CONTEXT}");
    let error = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap_err();
    assert!(error.to_string().contains("unusable ancestry"));
}

#[test]
fn focused_comment_page_rejects_context_rooted_at_another_post_without_postid() {
    let wrong_root = r#"<shreddit-comment thingid="t1_parent" parentid="t3_other"><div slot="comment">parent</div></shreddit-comment>"#;
    let html = format!("{wrong_root}{BODYLESS_FOCUS_WITH_CONTEXT}");
    let error = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap_err();
    assert!(error.to_string().contains("unusable ancestry"));
}

#[test]
fn focused_comment_page_rejects_conflicting_context_links() {
    let duplicate = BODYLESS_FOCUS_WITH_CONTEXT.replace("t1_parent", "t1_missing");
    for html in [
        format!("{CONTEXT_PARENT}{BODYLESS_FOCUS_WITH_CONTEXT}{duplicate}"),
        format!("{CONTEXT_PARENT}{duplicate}{BODYLESS_FOCUS_WITH_CONTEXT}"),
    ] {
        let error = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap_err();
        assert!(error.to_string().contains("conflicting parent links"));
    }
}

#[test]
fn focused_comment_page_rejects_conflicting_descendant_links_in_either_order() {
    let body = r#"<div slot="comment">child</div>"#;
    let alternate = FOCUSED_CHILD.replace("t1_focus", "t1_missing");
    let bodyless_child = FOCUSED_CHILD.replace(body, "");
    let bodyless_alternate = alternate.replace(body, "");
    let sibling = FOCUSED_CHILD.replace("t1_child", "t1_sibling");

    // Keep an unambiguous reply so either order would otherwise yield a usable branch.
    for (branch, alternate) in [
        (FOCUSED_CHILD, alternate.as_str()),
        (FOCUSED_CHILD, bodyless_alternate.as_str()),
        (bodyless_child.as_str(), alternate.as_str()),
    ] {
        for (first, second) in [(branch, alternate), (alternate, branch)] {
            let html = format!("{FOCUS_MARKER}{first}{second}{sibling}");
            let error = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET)
                .unwrap_err();
            assert!(error.to_string().contains("conflicting parent links"));
        }
    }
}

#[test]
fn focused_comment_page_rejects_conflicting_links_below_a_bodyless_descendant() {
    let parent = r#"<shreddit-comment thingid="t1_hidden" postid="t3_a1" parentid="t1_focus"></shreddit-comment>"#;
    let grandchild = comment("grandchild", Some("t1_hidden"), "alice", 2, "reply", "");
    let alternate = grandchild.replace("t1_hidden", "t1_missing");
    let html = format!("{FOCUS_MARKER}{grandchild}{alternate}{parent}{FOCUSED_CHILD}");
    let error = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap_err();
    assert!(error.to_string().contains("conflicting parent links"));
}

#[test]
fn focused_comment_page_ignores_conflicting_links_outside_the_branch() {
    let unrelated = comment("other", Some("t1_parent"), "alice", 1, "unrelated", "");
    let alternate = unrelated.replace("t1_parent", "t1_elsewhere");
    let html = format!(
        "{CONTEXT_PARENT}{BODYLESS_FOCUS_WITH_CONTEXT}{unrelated}{alternate}{FOCUSED_CHILD}"
    );
    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert_focused_child(&delta);
}

#[test]
fn focused_comment_page_accepts_duplicate_descendant_markers_with_the_same_parent() {
    let duplicate = FOCUSED_CHILD.replace(">child<", ">duplicate body<");
    let html = format!("{FOCUS_MARKER}{FOCUSED_CHILD}{duplicate}");
    let delta = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap();
    assert_focused_child(&delta);
}

#[test]
fn focused_comment_page_with_only_the_focus_returns_an_empty_delta() {
    let bodyless_focus = FOCUS_MARKER.replace(r#"<div slot="comment">focus</div>"#, "");
    for marker in [FOCUS_MARKER, bodyless_focus.as_str()] {
        let delta = focused_page(response_at(FOCUSED_TARGET, marker), FOCUSED_TARGET).unwrap();
        assert!(delta.is_empty());
    }
}

#[test]
fn focused_comment_page_accepts_gzip() {
    let html = format!("{FOCUS_MARKER}{FOCUSED_CHILD}");
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(html.as_bytes()).unwrap();
    let capture = CapturedResponse {
        encoding: "gzip".into(),
        bytes: encoder.finish().unwrap(),
        ..response_at(FOCUSED_TARGET, "")
    };
    let delta = focused_page(capture, FOCUSED_TARGET).unwrap();
    assert_focused_child(&delta);
}

#[test]
fn focused_comment_page_rejects_a_cycle_back_to_the_focus() {
    let cyclic_focus = FOCUS_MARKER.replace(r#"parentid="t3_a1""#, r#"parentid="t1_child""#);
    let bodyless_cycle = cyclic_focus.replace(r#"<div slot="comment">focus</div>"#, "");
    for marker in [cyclic_focus, bodyless_cycle] {
        let html = format!("{marker}{FOCUSED_CHILD}");
        assert!(focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).is_err());
    }
}

#[test]
fn focused_comment_page_rejects_a_cycle_through_a_bodyless_parent() {
    let cyclic_focus = FOCUS_MARKER.replace(r#"parentid="t3_a1""#, r#"parentid="t1_hidden""#);
    let bodyless_parent = r#"<shreddit-comment thingid="t1_hidden" postid="t3_a1" parentid="t1_child"></shreddit-comment>"#;
    let html = format!("{cyclic_focus}{bodyless_parent}{FOCUSED_CHILD}");
    let error = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap_err();
    assert!(error.to_string().contains("cyclic ancestry"));
}

#[test]
fn focused_comment_page_rejects_a_cycle_in_a_duplicate_focus_link() {
    let bodyless_cycle = r#"<shreddit-comment thingid="t1_focus" postid="t3_a1" parentid="t1_child"></shreddit-comment>"#;
    let html = format!("{FOCUS_MARKER}{bodyless_cycle}{FOCUSED_CHILD}");
    let error = focused_page(response_at(FOCUSED_TARGET, &html), FOCUSED_TARGET).unwrap_err();
    assert!(error.to_string().contains("cyclic ancestry"));
}

#[test]
fn focused_comment_page_rejects_matching_urls_outside_the_public_focused_route() {
    let html = format!("{FOCUS_MARKER}{FOCUSED_CHILD}");
    let default_port = "https://www.reddit.com:443/r/soccer/comments/a1/comment/focus";
    assert_focused_child(&focused_page(response_at(default_port, &html), FOCUSED_TARGET).unwrap());
    for target in [
        "http://www.reddit.com/r/soccer/comments/a1/comment/focus",
        "https://old.reddit.com/r/soccer/comments/a1/comment/focus",
        "https://www.reddit.com:444/r/soccer/comments/a1/comment/focus",
        "https://reader@www.reddit.com/r/soccer/comments/a1/comment/focus",
        "https://www.reddit.com/r/soccer/comments/a1/story/focus",
    ] {
        assert!(focused_page(response_at(target, &html), target).is_err(), "{target}");
    }
}

// `Url` normalizes this to FOCUSED_TARGET, so test each input independently.
const EMPTY_USERINFO_TARGET: &str = "https://@www.reddit.com/r/soccer/comments/a1/comment/focus";

#[test]
fn focused_comment_page_rejects_empty_userinfo_in_request_only() {
    let html = format!("{FOCUS_MARKER}{FOCUSED_CHILD}");
    assert!(focused_page(response_at(FOCUSED_TARGET, &html), EMPTY_USERINFO_TARGET).is_err());
}

#[test]
fn focused_comment_page_rejects_empty_userinfo_in_capture_only() {
    let html = format!("{FOCUS_MARKER}{FOCUSED_CHILD}");
    assert!(focused_page(response_at(EMPTY_USERINFO_TARGET, &html), FOCUSED_TARGET).is_err());
}

#[test]
fn focused_comment_discovery_stops_after_300_markers() {
    let skipped = r#"<shreddit-comment thingid="t1_other" postid="t3_other"></shreddit-comment>"#;
    let html = format!(
        r#"{}<shreddit-comment thingid="t1_focus" postid="t3_a1" permalink="/r/soccer/comments/a1/comment/focus"></shreddit-comment>
        <shreddit-comment thingid="t1_child" postid="t3_a1" permalink="/r/soccer/comments/a1/comment/child"></shreddit-comment>"#,
        skipped.repeat(299),
    );
    let document = scraper::Html::parse_document(&html);
    let targets = reddit_modern::focused_comment_targets(&document, "t3_a1");
    assert_eq!(targets.len(), 1);
    assert_eq!(
        targets.get("t1_focus").map(String::as_str),
        Some(FOCUSED_TARGET)
    );
}

#[test]
fn focused_comment_discovery_rejects_oversized_permalinks() {
    let prefix = "/r/soccer/comments/a1/comment/focus?q=";
    let at_limit = format!("{prefix}{}", "x".repeat(2048 - prefix.len()));
    let marker = |path: &str| {
        format!(r#"<shreddit-comment thingid="t1_focus" postid="t3_a1" permalink="{path}"></shreddit-comment>"#)
    };
    let document = scraper::Html::parse_document(&marker(&at_limit));
    let targets = reddit_modern::focused_comment_targets(&document, "t3_a1");
    let expected = format!("https://www.reddit.com{at_limit}");
    assert_eq!(targets.get("t1_focus"), Some(&expected));

    let document = scraper::Html::parse_document(&marker(&format!("{at_limit}x")));
    assert!(reddit_modern::focused_comment_targets(&document, "t3_a1").is_empty());
}

#[test]
fn focused_comment_discovery_and_parsing_agree_on_route_and_id_syntax() {
    for (post, segment, focus) in [
        ("a1", "comment", "focus"),
        ("a1", "story", "focus"),
        ("", "comment", "focus"),
        ("a-1", "comment", "focus"),
        ("a1", "comment", ""),
        ("a1", "comment", "fo-cus"),
    ] {
        let post_id = format!("t3_{post}");
        let focus_id = format!("t1_{focus}");
        let path = format!("/r/soccer/comments/{post}/{segment}/{focus}/");
        let target = format!("https://www.reddit.com{path}");
        let marker = format!(r#"<shreddit-comment thingid="{focus_id}" postid="{post_id}" permalink="{path}"></shreddit-comment>"#);
        let child = format!(r#"<shreddit-comment thingid="t1_child" postid="{post_id}" parentid="{focus_id}"><div slot="comment">child</div></shreddit-comment>"#);
        let html = format!("{marker}{child}");
        let document = scraper::Html::parse_document(&html);
        let targets = reddit_modern::focused_comment_targets(&document, &post_id);
        let parsed = reddit_html::parse_focused_comment_page(
            response_at(&target, &html),
            &post_id,
            &focus_id,
            &target,
        );
        if (post, segment, focus) == ("a1", "comment", "focus") {
            assert_eq!(targets.get(&focus_id), Some(&target));
            assert_focused_child(&parsed.unwrap());
        } else {
            assert!(targets.is_empty(), "{target}");
            assert!(parsed.is_err(), "{target}");
        }
    }
}

#[test]
fn listing_reads_posts_flair_thumbnail_and_skips_ads() {
    let html = format!(
        r#"<html><body><shreddit-feed>
        <shreddit-ad-post id="t3_ad1" post-title="Buy now" permalink="/r/soccer/comments/ad1/buy/"></shreddit-ad-post>
        {}{}{MORE}</shreddit-feed></body></html>"#,
        post("a1", "soccer", "link", "", r#"<div slot="thumbnail"><a href="https://news.example.org/a1"><img src="https://external-preview.redd.it/thumb.png?width=140"></a></div>"#),
        post("a2", "soccer", "text", "", r#"<shreddit-post-text-body slot="text-body"><div class="md"><p>First line</p><p>See <a href="https://example.org/x">this</a></p></div></shreddit-post-text-body>"#),
    );
    let page = reddit_html::parse(response("/r/soccer/", &html)).unwrap();
    assert_eq!(page.layout.as_deref(), Some("modern"));
    assert_eq!(
        page.more_url.as_deref(),
        Some("/svc/shreddit/community-more-posts/best/?after=abc%3D%3D&t=DAY&name=soccer&adDistance=2")
    );
    let ids: Vec<_> = page.threads.iter().map(|thread| thread.id.as_str()).collect();
    assert_eq!(ids, ["t3_a1", "t3_a2"]);
    let first = &page.threads[0];
    assert_eq!(first.title, "Story a1");
    assert_eq!(first.subreddit, "soccer");
    assert_eq!(first.flair.as_deref(), Some("news"));
    assert_eq!(first.link_url.as_deref(), Some("https://example.org/a1"));
    assert_eq!(
        first.permalink.as_deref(),
        Some("https://www.reddit.com/r/soccer/comments/a1/story_a1/")
    );
    assert_eq!(first.comments_status.as_deref(), Some("not_loaded"));
    assert!(first.thumbnail_url.as_deref().is_some_and(|url| url.contains("external-preview.redd.it")));
    assert!(first.media_urls.is_empty());
    assert_eq!(page.threads[1].body, "First line\n\nSee this (https://example.org/x)");
}

#[test]
fn listing_without_a_continuation_does_not_wait_for_one() {
    let html = format!("<html><body>{}</body></html>", post("a1", "soccer", "text", "", ""));
    let page = reddit_html::parse(response("/r/soccer/", &html)).unwrap();
    assert_eq!(page.more_url, None);
}

#[test]
fn listing_rejects_posts_from_other_communities() {
    let html = format!(
        "<html><body>{}{}</body></html>",
        post("a1", "soccer", "text", "", ""),
        post("b1", "tennis", "text", "", "")
    );
    let page = reddit_html::parse(response("/r/soccer/", &html)).unwrap();
    assert_eq!(page.threads.len(), 1);
    let popular = reddit_html::parse(response("/r/popular/", &html)).unwrap();
    assert_eq!(popular.threads.len(), 2);
}

#[test]
fn media_prefers_originals_and_never_duplicates_the_link() {
    let image = post(
        "i1",
        "pics",
        "image",
        r#"content-href="https://i.redd.it/i1.jpeg""#,
        r#"<div slot="post-media-container"><img src="https://preview.redd.it/i1.jpeg?width=640"><img src="https://i.redd.it/i1.jpeg"></div>"#,
    )
    .replace(r#"content-href="https://example.org/i1" "#, "");
    let gallery = post(
        "g1",
        "pics",
        "gallery",
        "",
        r#"<div slot="post-media-container"><gallery-carousel><img src="https://preview.redd.it/p1.jpeg?width=640"><img src="https://i.redd.it/g-one.jpeg"><img src="https://i.redd.it/g-two.jpeg"><img src="https://www.redditstatic.com/avatars/x.png"></gallery-carousel></div>"#,
    );
    let video = post(
        "v1",
        "pics",
        "video",
        "",
        r#"<div slot="post-media-container"><shreddit-player src="https://v.redd.it/abc123/HLSPlaylist.m3u8?f=hd"></shreddit-player></div>"#,
    );
    let preview_only = post(
        "p1",
        "pics",
        "image",
        "",
        r#"<div slot="post-media-container"><img src="https://preview.redd.it/only.jpeg?width=640"></div>"#,
    );
    let html = format!("<html><body>{image}{gallery}{video}{preview_only}</body></html>");
    let page = reddit_html::parse(response("/r/pics/", &html)).unwrap();
    let by_id = |id: &str| page.threads.iter().find(|thread| thread.id == id).unwrap();
    assert_eq!(by_id("t3_i1").media_urls, ["https://i.redd.it/i1.jpeg"]);
    assert_eq!(
        by_id("t3_g1").media_urls,
        ["https://i.redd.it/g-one.jpeg", "https://i.redd.it/g-two.jpeg"]
    );
    assert_eq!(by_id("t3_v1").media_urls.len(), 1);
    assert!(by_id("t3_v1").media_urls[0].starts_with("https://v.redd.it/abc123/"));
    assert_eq!(by_id("t3_p1").media_urls.len(), 1);
}

fn comment(id: &str, parent: Option<&str>, author: &str, depth: u8, body: &str, children: &str) -> String {
    let parent = parent.map(|parent| format!(r#"parentId="{parent}""#)).unwrap_or_default();
    format!(
        r#"<shreddit-comment author="{author}" thingId="t1_{id}" depth="{depth}" {parent} postId="t3_a1" permalink="/r/soccer/comments/a1/comment/{id}/" score="3" slot="children-x">
        <div slot="commentMeta">{author} 2 days ago</div>
        <div slot="comment"><div class="md"><p>{body}</p></div></div>{children}</shreddit-comment>"#
    )
}

#[test]
fn comment_player_is_owned_by_its_comment_and_preserves_the_post() {
    let player = r#"<shreddit-player src="https://v.redd.it/link/a1/asset/xyz/HLSPlaylist.m3u8?f=sd&amp;v=1">
        <style>.buffering-track-fill {}</style>Sorry, something went wrong when loading this video.
        </shreddit-player>"#;
    let reply = comment("c2", Some("t1_c1"), "bob", 1, player, "");
    let top = comment("c1", None, "alice", 0, "Original comment", &reply);
    let html = format!(r#"<html><body>{}<shreddit-comment-tree id="comment-tree" post-id="t3_a1">{top}</shreddit-comment-tree></body></html>"#,
        post("a1", "soccer", "text", "", ""));
    let mut page = reddit_html::parse(response("/r/soccer/comments/a1/story_a1/", &html)).unwrap();
    let thread = page.threads.remove(0);
    assert!(thread.comments[0].video_url.is_none());
    assert_eq!(thread.comments[1].parent_id, "t1_c1");
    assert!(!thread.comments[1].body.contains("buffering-track-fill"));
    let expected = "https://v.redd.it/link/a1/asset/xyz/HLSPlaylist.m3u8?f=sd&v=1";
    assert_eq!(thread.comments[1].video_url.as_deref(), Some(expected));
    let video = reddit_offline::media::comment_video(thread, "t1_c2").unwrap();
    assert_eq!(video.id, "t3_comment_a1_c2");
    assert_eq!(reddit_offline::media::sources(&video), [expected]);
}

#[test]
fn post_page_reads_nested_comments_and_ignores_related_posts() {
    let nested = comment("c2", Some("t1_c1"), "bob", 1, "Reply text", "");
    let top = comment("c1", None, "alice", 0, "Top   comment", &nested)
        .replacen("score=\"3\"", "score=\"3\" created=\"2026-03-16T12:00:00Z\"", 1);
    let other = comment("c3", None, "carol", 0, "Second thread", "");
    let removed = comment("c4", None, "dave", 0, "", "");
    let html = format!(
        r#"<html><body>
        {}
        <shreddit-comment-tree id="comment-tree" post-id="t3_a1">{top}{other}{removed}</shreddit-comment-tree>
        <aside>{}</aside></body></html>"#,
        post("a1", "soccer", "text", "", r#"<shreddit-post-text-body slot="text-body"><div class="md"><p>Body</p></div></shreddit-post-text-body>"#),
        post("rel1", "soccer", "text", "", ""),
    );
    let page = reddit_html::parse(response("/r/soccer/comments/a1/story_a1/", &html)).unwrap();
    assert_eq!(page.threads.len(), 1);
    let thread = &page.threads[0];
    assert_eq!(thread.id, "t3_a1");
    assert_eq!(thread.body, "Body");
    assert_eq!(thread.comments_status.as_deref(), Some("partial_proxy"));
    assert_eq!(thread.comments[0].score, Some(3));
    assert_eq!(thread.comments[0].created.as_deref(), Some("2026-03-16T12:00:00Z"));
    assert!(thread.comments[1].created.is_none());
    let comments: Vec<_> = thread
        .comments
        .iter()
        .map(|c| (c.id.as_str(), c.parent_id.as_str(), c.author.as_deref(), c.body.as_str()))
        .collect();
    assert_eq!(
        comments,
        [
            ("t1_c1", "t3_a1", Some("alice"), "Top comment"),
            ("t1_c2", "t1_c1", Some("bob"), "Reply text"),
            ("t1_c3", "t3_a1", Some("carol"), "Second thread"),
        ]
    );
}

#[test]
fn post_page_preserves_explicit_comment_markers_and_nested_graph() {
    let nested = comment("child", Some("t1_deleted"), "alice", 1, "child survives", "");
    let deleted = comment("deleted", None, "[deleted]", 0, "[deleted]", &nested);
    let removed = comment("removed", None, "bob", 0, "[removed]", "");
    // The parent has no own body slot. Neither its author nor its descendant's
    // body is evidence of a body for the parent.
    let own_reply = comment("reply", Some("t1_bodyless"), "carol", 1, "reply owns this text", "");
    let bodyless = format!(
        r#"<shreddit-comment thingid="t1_bodyless" postid="t3_a1" author="[deleted]">{own_reply}</shreddit-comment>"#
    );
    let html = format!(
        "{}<shreddit-comment-tree>{deleted}{removed}{bodyless}</shreddit-comment-tree>",
        post("a1", "soccer", "text", "", "")
    );
    let page = reddit_html::parse(response("/r/soccer/comments/a1/story_a1/", &html)).unwrap();
    let thread = &page.threads[0];
    assert_eq!(thread.comment_count, Some(7));
    assert_eq!(thread.comments.len(), 4);
    assert_eq!(thread.comments_status.as_deref(), Some("partial_proxy"));
    let comments: Vec<_> = thread.comments.iter().map(|comment| (
        comment.id.as_str(), comment.parent_id.as_str(),
        comment.source_parent_id.as_deref(), comment.body.as_str()
    )).collect();
    assert_eq!(comments, [
        ("t1_deleted", "t3_a1", None, "[deleted]"),
        ("t1_child", "t1_deleted", None, "child survives"),
        ("t1_removed", "t3_a1", None, "[removed]"),
        ("t1_reply", "t3_a1", Some("t1_bodyless"), "reply owns this text"),
    ]);
}

#[test]
fn post_page_keeps_the_comment_prefix_within_the_original_body_budget() {
    let body = "x".repeat(3000);
    let comments = (0..170)
        .map(|index| {
            // The first reply's parent lies just outside the retained prefix.
            let parent = (index == 0).then_some("t1_c116");
            comment(&format!("c{index}"), parent, "alice", 0, &body, "")
        })
        .collect::<String>();
    let detail_post = post("a1", "soccer", "text", "", "");
    let html = format!("{detail_post}<shreddit-comment-tree>{comments}</shreddit-comment-tree>");
    let page = reddit_html::parse(response("/r/soccer/comments/a1/story_a1/", &html)).unwrap();

    assert_eq!(page.threads.len(), 1);
    let thread = &page.threads[0];
    assert_eq!(thread.id, "t3_a1");
    assert_eq!(thread.comments_status.as_deref(), Some("partial_proxy"));
    assert_eq!(thread.comments.len(), 116);
    for (index, reply) in thread.comments.iter().enumerate() {
        assert_eq!(reply.id, format!("t1_c{index}"));
        assert_eq!(reply.parent_id, "t3_a1");
        assert_eq!(reply.source_parent_id.as_deref(), (index == 0).then_some("t1_c116"));
        assert_eq!(reply.body.len(), 3000);
    }
}

#[test]
fn comment_with_a_missing_parent_attaches_to_the_post() {
    let orphan = comment("c9", Some("t1_gone"), "erin", 3, "Orphan", "");
    let html = format!(
        "<html><body>{}<shreddit-comment-tree>{orphan}</shreddit-comment-tree></body></html>",
        post("a1", "soccer", "text", "", "")
    );
    let page = reddit_html::parse(response("/r/soccer/comments/a1/story_a1/", &html)).unwrap();
    let reply = &page.threads[0].comments[0];
    assert_eq!(reply.parent_id, "t3_a1");
    assert_eq!(reply.source_parent_id.as_deref(), Some("t1_gone"));
}

#[test]
fn conflicting_bodyless_duplicate_does_not_authorize_a_parent_repair() {
    let child = comment("c9", Some("t1_gone"), "erin", 3, "Orphan", "");
    let duplicate = r#"<shreddit-comment thingid="t1_c9" postid="t3_a1" parentid="t1_other"></shreddit-comment>"#;
    for comments in [format!("{child}{duplicate}"), format!("{duplicate}{child}")] {
        let post = post("a1", "soccer", "text", "", "");
        let html = format!("{post}<shreddit-comment-tree>{comments}</shreddit-comment-tree>");
        let page = reddit_html::parse(response("/r/soccer/comments/a1/story_a1/", &html)).unwrap();
        let reply = &page.threads[0].comments[0];
        assert_eq!(reply.parent_id, "t3_a1");
        assert_eq!(reply.source_parent_id, None);
    }
}

#[test]
fn zero_comment_post_is_confirmed_empty() {
    let html = format!(
        "<html><body>{}</body></html>",
        post("a1", "soccer", "text", "", "").replace(r#"comment-count="7""#, r#"comment-count="0""#)
    );
    let page = reddit_html::parse(response("/r/soccer/comments/a1/story_a1/", &html)).unwrap();
    assert_eq!(page.threads[0].comments_status.as_deref(), Some("empty_confirmed"));
    assert!(browsing::comments_ready(&page.threads[0]));
}

#[test]
fn native_listing_shell_only_corrects_casing_of_the_same_public_listing() {
    let shell = |target: &str| {
        let body = format!(r#"<div id="canonical-url-updater" value="{target}"></div>"#);
        reddit_html::parse_native(response("/r/denmark/new/", &body)).err()
            .and_then(|error| error.downcast::<reddit_html::ListingCase>().ok())
    };
    let spelling = shell("https://www.reddit.com/r/Denmark/new/").unwrap();
    assert_eq!(spelling.name, "Denmark");
    assert_eq!(spelling.path, "/r/denmark/new/");
    for rejected in [
        "https://example.org/r/Denmark/new/", "/r/Denmark/top/", "/r/sweden/new/",
        "/r/denmark/new/", "/r/Denmark/comments/a1/post/",
    ] {
        assert!(shell(rejected).is_none(), "{rejected}");
    }
}

#[test]
fn verification_page_and_unslugged_post_shell_are_interim() {
    let challenge = r#"<html><body><main></main><form hidden method="GET" action="/r/soccer/">
        <input type="hidden" name="solution" /><input type="hidden" name="js_challenge" value="1"/>
        <input type="hidden" name="jsc_token" value="t"/></form></body></html>"#;
    for path in ["/r/soccer/", "/search/?q=goal", "/r/soccer/comments/a1/story_a1/"] {
        let error = err_of(reddit_html::parse(response(path, challenge)));
        assert!(reddit_html::is_interim(&error), "{path}: {error}");
    }
    let shell = r#"<html><body><shreddit-app pageType="post_detail"></shreddit-app>
        <div id="canonical-url-updater" value="https://www.reddit.com/r/soccer/comments/a1/story_a1/"></div></body></html>"#;
    let error = err_of(reddit_html::parse(response("/r/soccer/comments/a1/", shell)));
    assert!(reddit_html::is_interim(&error), "{error}");
    // Anything else that holds no posts is still a failed acquisition.
    let error = err_of(reddit_html::parse(response("/r/soccer/", "<html><body><p>Hi</p></body></html>")));
    assert!(!reddit_html::is_interim(&error), "{error}");
}

fn search_result(id: &str, sub: &str, comments: u32) -> String {
    format!(
        r#"<search-telemetry-tracker data-testid="search-sdui-post" data-thingid="t3_{id}"><div data-testid="search-post-unit">
        <h2><a data-testid="post-title" href="/r/{sub}/comments/{id}/story/" aria-label="Aria {id}"><faceplate-screen-reader-content>Result {id}</faceplate-screen-reader-content></a></h2>
        <div data-testid="sdui-post-unit"><a href="/r/{sub}/">r/{sub}</a>
        <a data-testid="post-title-text" id="search-post-title-t3_{id}" href="/r/{sub}/comments/{id}/story/"> Result {id} </a>
        <div data-testid="search-counter-row"><span><faceplate-number number="2"></faceplate-number> votes</span><span><faceplate-number number="{comments}"></faceplate-number> comments</span></div></div></div></search-telemetry-tracker>"#
    )
}

fn search_preview_result(id: &str, sub: &str) -> String {
    format!(
        r#"<faceplate-search-result data-testid="search-post-with-content-preview">
        <div data-testid="search-counter-row">
        <a data-testid="post-title-text" href="/r/{sub}/comments/{id}/story/">Preview {id}</a>
        <a data-testid="post-title" href="/r/{sub}/comments/{id}/story/">Preview {id}</a>
        </div></faceplate-search-result>"#
    )
}

#[test]
fn search_results_and_challenge_resubmission_are_recognized() {
    let html = format!(
        "<html><body><search-results-page-tabs></search-results-page-tabs>{}{}{}</body></html>",
        search_result("s1", "rust", 3),
        search_result("s2", "golang", 0),
        search_result("s1", "rust", 3),
    );
    // The verification step re-sends the query with extra fields appended.
    let url = "/search/?solution=aa&js_challenge=1&jsc_token=tok&jsc_orig_r=&q=rust+async&sort=new&t=week";
    let page = reddit_html::parse(response(url, &html)).unwrap();
    assert_eq!(page.url, "https://www.reddit.com/search/?q=rust+async&sort=new&t=week");
    let found: Vec<_> = page.threads.iter().map(|t| (t.id.as_str(), t.subreddit.as_str(), t.title.as_str())).collect();
    assert_eq!(found, [("t3_s1", "rust", "Result s1"), ("t3_s2", "golang", "Result s2")]);

    let scoped = reddit_html::parse(response("/r/rust/search/?q=async&restrict_sr=on&sort=new&t=week", &html)).unwrap();
    assert_eq!(scoped.threads.len(), 1, "results from other communities are not accepted");
}

#[test]
fn global_search_includes_preview_cards_and_keeps_scope_and_deduplication() {
    let html = format!(
        "<html><body><search-results-page-tabs></search-results-page-tabs>{}{}{}{}{}{}</body></html>",
        search_result("sdui", "rust", 3),
        search_preview_result("p1", "rust"),
        search_preview_result("p2", "golang"),
        search_preview_result("p3", "rust"),
        search_preview_result("p4", "programmingcirclejerk"),
        search_preview_result("p1", "rust"),
    );
    let page = reddit_html::parse(response("/search/?q=rust", &html)).unwrap();
    let ids: Vec<_> = page.threads.iter().map(|thread| thread.id.as_str()).collect();
    assert_eq!(ids, ["t3_sdui", "t3_p1", "t3_p2", "t3_p3", "t3_p4"]);

    let scoped = reddit_html::parse(response(
        "/r/rust/search/?q=rust&restrict_sr=on",
        &html,
    ))
    .unwrap();
    let scoped_ids: Vec<_> = scoped.threads.iter().map(|thread| thread.id.as_str()).collect();
    assert_eq!(scoped_ids, ["t3_sdui", "t3_p1", "t3_p3"]);
}

const SEARCH_TABS: &str = "<search-results-page-tabs></search-results-page-tabs>";
const SEARCH_SORT_DROPDOWN: &str = "<search-sort-dropdown-menu></search-sort-dropdown-menu>";

#[test]
fn search_without_results_is_valid_only_on_a_results_page() {
    let path = "/search/?q=nothing&sort=new&t=week";
    for shell in [SEARCH_TABS, SEARCH_SORT_DROPDOWN] {
        let page = reddit_html::parse(response(path, shell)).unwrap();
        assert_eq!(page.layout.as_deref(), Some("modern"));
        assert!(page.threads.is_empty());
        assert!(page.more_url.is_none());
    }
    assert!(reddit_html::parse(response(path, "<html><body></body></html>")).is_err());
}

#[test]
fn search_sort_dropdown_does_not_make_a_classic_listing_modern() {
    let html = format!(
        r#"{SEARCH_SORT_DROPDOWN}<div class="thing link" data-fullname="t3_a1"><a class="title" href="/r/rust/comments/a1/story/">Story</a></div>"#,
    );
    let page = reddit_html::parse(response("/r/rust/", &html)).unwrap();
    assert_eq!(page.layout.as_deref(), Some("classic"));
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].id, "t3_a1");
}

#[test]
fn search_sort_dropdown_does_not_override_valid_classic_search_rows() {
    let html = format!(
        r#"{SEARCH_SORT_DROPDOWN}<div class="search-result-listing">
        <div class="search-result-link">
            <a class="search-title" href="/r/rust/comments/a1/story/">Classic result</a>
        </div></div>"#,
    );
    let page = reddit_html::parse(response("/search/?q=rust", &html)).unwrap();
    assert_eq!(page.layout.as_deref(), Some("classic"));
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].id, "t3_a1");
    assert_eq!(page.threads[0].title, "Classic result");
    assert!(page.more_url.is_none());

    // Existing modern signals still take priority in a mixed document.
    let html = format!("{html}{}", search_result("modern", "rust", 0));
    let page = reddit_html::parse(response("/search/?q=rust", &html)).unwrap();
    assert_eq!(page.layout.as_deref(), Some("modern"));
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].id, "t3_modern");
}

// Repository history (99ef2d8, c4dcf3f) uses faceplate-partial[src] for
// search paging, including nested markers. These fixtures use synthetic cursors.
fn search_marker(target: &str, content: &str) -> String {
    let src = target.replace('&', "&amp;");
    format!(r#"<faceplate-partial src="{src}">{content}</faceplate-partial>"#)
}

const GLOBAL_SEARCH: &str = "https://www.reddit.com/search/?q=rust+async";
const GLOBAL_PARTIAL: &str =
    "/svc/shreddit/search/?cursor=opaque1&q=rust%20async&sort=relevance&t=all";
const SCOPED_SEARCH: &str =
    "https://www.reddit.com/r/rust/search/?q=borrow+checker&restrict_sr=on&sort=new&t=week";
const SCOPED_PARTIAL: &str =
    "/svc/shreddit/r/rust/search/?cursor=opaque1&q=borrow%20checker&sort=new&t=week";

#[test]
fn aggregate_initial_search_keeps_cross_community_rows_without_paging() {
    for scope in ["popular", "all", "PoPuLaR", "aLl"] {
        let parent = SCOPED_SEARCH.replace("/r/rust/", &format!("/r/{scope}/"));
        let target = SCOPED_PARTIAL.replace("/r/rust/", &format!("/r/{scope}/"));
        let html = format!(
            "{}{}{}{}",
            search_result("first", "rust", 3),
            search_preview_result("second", "golang"),
            search_marker(&target, ""),
            search_preview_result("first", "rust"),
        );
        let page = reddit_html::parse(response_at(&parent, &html)).unwrap();
        assert_eq!(page.url, parent);
        assert_eq!(page.layout.as_deref(), Some("modern"));
        let rows: Vec<_> = page
            .threads
            .iter()
            .map(|thread| (thread.id.as_str(), thread.subreddit.as_str()))
            .collect();
        assert_eq!(rows, [("t3_first", "rust"), ("t3_second", "golang")]);
        assert!(page.more_url.is_none(), "advertised a cursor for /r/{scope}");
    }
}

#[test]
fn global_search_advertises_only_the_scoped_target_and_keeps_it_internal() {
    let html = format!(
        "{}{}{}",
        search_result("first", "rust", 3),
        search_marker(GLOBAL_PARTIAL, ""),
        search_marker(
            "/svc/shreddit/search/?cursor=unrelated&q=rust&sort=new&t=all",
            "",
        ),
    );
    let page = reddit_html::parse(response_at(
        "https://old.reddit.com/search/?q=rust+async&solution=ignored#ignored",
        &html,
    ))
    .unwrap();
    assert_eq!(page.url, GLOBAL_SEARCH);
    assert_eq!(page.more_url.as_deref(), Some(GLOBAL_PARTIAL));
    assert_eq!(page.threads[0].id, "t3_first");
    let json = serde_json::to_string(&page).unwrap();
    assert!(!json.contains("more_url"));
    assert!(!json.contains("/svc/shreddit/search"));
    assert!(!json.contains("opaque1"));
    assert!(reddit_html::parse(response(GLOBAL_PARTIAL, &html)).is_err());
}

#[test]
fn recognized_search_shell_can_advertise_its_first_fragment_before_cards() {
    let loader = search_marker(GLOBAL_PARTIAL, "");
    for shell in [SEARCH_TABS, SEARCH_SORT_DROPDOWN] {
        let html = format!("{shell}{loader}");
        let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
        assert_eq!(page.layout.as_deref(), Some("modern"));
        assert!(page.threads.is_empty());
        assert_eq!(page.more_url.as_deref(), Some(GLOBAL_PARTIAL));
    }
    assert!(reddit_html::parse(response_at(GLOBAL_SEARCH, &loader)).is_err());
}

#[test]
fn global_search_fragment_skips_the_echo_and_deduplicates_rows_and_next_cursor() {
    let next = "/svc/shreddit/search/?q=rust+async&t=all&sort=relevance&cursor=opaque%32";
    let echo = "/svc/shreddit/search/?q=rust+async&t=all&sort=relevance&cursor=opaque%31";
    let content = format!(
        "{}{}{}{}{}",
        search_result("second", "rust", 0),
        search_preview_result("third", "golang"),
        search_preview_result("second", "rust"),
        search_marker(&GLOBAL_PARTIAL.replace("opaque1", "opaque2"), ""),
        search_marker(next, ""),
    );
    let html = search_marker(echo, &content);
    let page = reddit_html::parse_search_partial(
        response(GLOBAL_PARTIAL, &html),
        "https://old.reddit.com/search/?q=rust+async&solution=ignored#ignored",
    )
    .unwrap();
    assert_eq!(page.url, GLOBAL_SEARCH);
    assert_eq!(page.layout.as_deref(), Some("modern"));
    assert_eq!(page.more_url.as_deref(), Some(next));
    let ids: Vec<_> = page.threads.iter().map(|thread| thread.id.as_str()).collect();
    assert_eq!(ids, ["t3_second", "t3_third"]);
    assert_eq!(page.threads[1].subreddit, "golang");
    assert_eq!(page.threads[0].comments_status.as_deref(), Some("not_loaded"));
    page.validate().unwrap();
}

#[test]
fn search_compares_strictly_decoded_queries_and_preserves_target_bytes() {
    let parent = "https://www.reddit.com/search/?%71=caf%c3%a9+%25+%EF%BF%BD";
    let initial_url = format!("{parent}&solution=ignored");
    let target = "/svc/shreddit/search/?t=all&cursor=next%2b%25&q=caf%C3%A9%20%25%20%EF%BF%BD&sort=relevance";
    let card = search_preview_result("result", "rust");
    let valid_html = format!("{card}{}", search_marker(target, ""));
    let page = reddit_html::parse(response_at(&initial_url, &valid_html)).unwrap();
    assert_eq!(page.url, parent);
    assert_eq!(page.more_url.as_deref(), Some(target));
    assert!(reddit_html::parse_search_partial(response(target, &card), parent).is_ok());

    for malformed in [
        target.replace("%EF%BF%BD", "%FF"),
        target.replace("%25%20", "%%20"),
    ] {
        let html = format!("{card}{}", search_marker(&malformed, ""));
        let page = reddit_html::parse(response_at(parent, &html)).unwrap();
        assert_eq!(page.threads.len(), 1);
        assert!(page.more_url.is_none(), "advertised {malformed}");
        // A lossy or malformed query cannot establish same-search identity.
        let fragment = reddit_html::parse_search_partial(response(target, &html), parent).unwrap();
        assert!(fragment.more_url.is_none(), "advertised {malformed}");
        assert!(reddit_html::parse_search_partial(response(&malformed, &card), parent).is_err());
    }
}

#[test]
fn invalid_same_scope_search_markers_leave_the_first_page_usable_but_reject_fragments() {
    let card = search_preview_result("result", "rust");
    let next = SCOPED_PARTIAL.replace("opaque1", "opaque2");
    for cursor in [
        "".to_owned(),
        "cursor=&".to_owned(),
        "cursor=bad%&".to_owned(),
        "cursor=%FF&".to_owned(),
        "cursor=%0A&".to_owned(),
        "cursor=bad\tvalue&".to_owned(),
        "cursor=one&cursor=two&".to_owned(),
        format!("cursor={}&", "x".repeat(1025)),
        format!("cursor={}&", "x".repeat(browsing::MAX_SEARCH_TARGET_BYTES)),
    ] {
        let invalid = SCOPED_PARTIAL.replace("cursor=opaque1&", &cursor);
        let html = format!("{card}{}", search_marker(&invalid, ""));
        let page = reddit_html::parse(response_at(SCOPED_SEARCH, &html)).unwrap();
        assert_eq!(page.threads.len(), 1);
        assert!(page.more_url.is_none(), "advertised an invalid cursor");
        let mixed = format!("{}{html}", search_marker(&next, ""));
        let page = reddit_html::parse(response_at(SCOPED_SEARCH, &mixed)).unwrap();
        assert_eq!(page.more_url.as_deref(), Some(next.as_str()));
        for html in [html, mixed] {
            let error = err_of(reddit_html::parse_search_partial(
                response(SCOPED_PARTIAL, &html), SCOPED_SEARCH,
            ));
            assert!(error.contains("invalid next continuation"), "{error}");
        }
    }
}

#[test]
fn repeated_identity_and_community_case_recognize_invalid_markers_only() {
    let card = search_preview_result("result", "rust");
    let next = SCOPED_PARTIAL.replace("opaque1", "opaque2");
    let case_only = next.replace("/r/rust/", "/r/RuSt/");
    for invalid in [
        format!("{next}&%71=borrow+checker"),
        format!("{next}&s%6Frt=%6Eew"),
        format!("{next}&%74=w%65ek"),
        case_only.clone(),
        format!("{case_only}&%71=borrow+checker&sort=new&t=week"),
    ] {
        let html = format!("{card}{}", search_marker(&invalid, ""));
        let initial = reddit_html::parse(response_at(SCOPED_SEARCH, &html)).unwrap();
        assert_eq!(initial.threads.len(), 1);
        assert!(initial.more_url.is_none(), "advertised {invalid}");
        assert!(reddit_html::parse_search_partial(response(&invalid, &card), SCOPED_SEARCH).is_err());
        let error = err_of(reddit_html::parse_search_partial(
            response(SCOPED_PARTIAL, &html), SCOPED_SEARCH,
        ));
        assert!(error.contains("invalid next continuation"), "{invalid}: {error}");
    }
}

#[test]
fn conflicting_or_lossy_identity_repeats_do_not_identify_a_loader() {
    let parent = SCOPED_SEARCH.replace("borrow+checker", "%25+%EF%BF%BD");
    let current = SCOPED_PARTIAL.replace("borrow%20checker", "%25+%EF%BF%BD");
    let card = search_preview_result("result", "rust");
    for field in ["q=other", "%71=%25+%FF", "q=%+%EF%BF%BD", "sort=top", "t=month"] {
        for invalid in [
            format!("{current}&{field}"),
            current.replacen('?', &format!("?{field}&"), 1),
        ] {
            let html = format!("{card}{}", search_marker(&invalid, ""));
            let fragment =
                reddit_html::parse_search_partial(response(&current, &html), &parent).unwrap();
            assert_eq!(fragment.threads.len(), 1);
            assert!(fragment.more_url.is_none(), "advertised {invalid}");
        }
    }
}

#[test]
fn oversized_search_markers_require_bounded_evidence_that_they_are_unrelated() {
    let card = search_preview_result("result", "rust");
    let (path, _) = SCOPED_PARTIAL.split_once('?').unwrap();
    let padding = "x".repeat(browsing::MAX_SEARCH_TARGET_BYTES);
    let next = SCOPED_PARTIAL.replace("opaque1", "opaque2");
    // Empty form fields do not affect a valid query at the inclusive limit.
    let at_query_limit = format!(
        "{next}{}",
        "&".repeat(2048 - next.split_once('?').unwrap().1.len()),
    );
    let at_target_limit = format!(
        "{}{next}",
        " ".repeat(browsing::MAX_SEARCH_TARGET_BYTES - next.len()),
    );
    for (valid, expected) in [(&at_query_limit, &at_query_limit), (&at_target_limit, &next)] {
        let html = format!("{card}{}", search_marker(valid, ""));
        let fragment =
            reddit_html::parse_search_partial(response(SCOPED_PARTIAL, &html), SCOPED_SEARCH).unwrap();
        assert_eq!(fragment.more_url.as_deref(), Some(expected.as_str()));
    }

    for (invalid, unrelated) in [
        (format!("{at_query_limit}&"), false),
        (format!(" {at_target_limit}"), false),
        (format!("{next}&extra={padding}"), false),
        (format!("{path}?cursor={padding}&q=other&sort=new&t=week"), false),
        (format!("{path}?cursor={}&q=other&sort=new&t=week", "x".repeat(2048)), false),
        // The raw query fits, but URL percent-encoding pushes the conflicting
        // identity beyond the bounded scan of the normalized query.
        (format!("{path}?cursor={}&q=other&sort=new&t=week", "é".repeat(400)), false),
        (format!("{path}?q=other&cursor={}", "x".repeat(2048)), true),
        (format!("{path}?q=other&cursor={padding}"), true),
        (format!("{path}?q=borrow%20checker&q=other&cursor={padding}"), true),
        (format!("{}?cursor={padding}", path.replace("/rust/", "/go/")), true),
        (format!("https://example.com{path}?cursor={padding}"), true),
        (format!("{}{next}", " ".repeat(browsing::MAX_SEARCH_TARGET_BYTES)), false),
        (format!("{path}{padding}/../?q=other"), false),
        (format!("/{}é?q=other", "x".repeat(browsing::MAX_SEARCH_TARGET_BYTES - 2)), false),
        (format!("{path}?q=other#{padding}"), true),
    ] {
        let html = format!("{card}{}", search_marker(&invalid, ""));
        let initial = reddit_html::parse(response_at(SCOPED_SEARCH, &html)).unwrap();
        assert_eq!(initial.threads.len(), 1);
        assert!(initial.more_url.is_none());
        let fragment =
            reddit_html::parse_search_partial(response(SCOPED_PARTIAL, &html), SCOPED_SEARCH);
        if unrelated {
            assert!(fragment.unwrap().more_url.is_none());
        } else {
            let error = err_of(fragment);
            assert!(error.contains("invalid next continuation"), "{error}");
        }
    }
}

#[test]
fn community_search_fragment_keeps_only_its_community_and_can_end_paging() {
    let good = search_preview_result("last", "Rust");
    let bootstrap = format!(
        "{}{}",
        search_result("first", "rust", 3),
        search_marker(&format!("https://www.reddit.com{SCOPED_PARTIAL}"), "")
            .replacen(" src=", " method=\"GET\" src=", 1),
    );
    let page = reddit_html::parse(response_at(SCOPED_SEARCH, &bootstrap)).unwrap();
    assert_eq!(page.more_url.as_deref(), Some(SCOPED_PARTIAL));

    let html = format!(
        "{}{}{}{}{}{}{}",
        search_preview_result("external", "rust")
            .replace("href=\"/r/", "href=\"https://example.com/r/"),
        search_preview_result("outside", "golang"),
        good,
        search_marker(GLOBAL_PARTIAL, ""),
        search_marker(&SCOPED_PARTIAL.replace("t=week", "t=month"), ""),
        search_marker(&SCOPED_PARTIAL.replace("/r/rust/", "/r/go/").replace("opaque1", "bad%"), ""),
        search_marker(&SCOPED_PARTIAL.replace("t=week", "t=month").replace("opaque1", ""), ""),
    );
    let page = reddit_html::parse_search_partial(response(SCOPED_PARTIAL, &html), SCOPED_SEARCH)
        .unwrap();
    assert_eq!(page.url, SCOPED_SEARCH);
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].id, "t3_last");
    assert!(page.more_url.is_none());
    page.validate().unwrap();
}

#[test]
fn search_fragments_still_require_literal_community_matches_for_aggregate_names() {
    let other_rows = format!(
        "{}{}",
        search_result("first", "rust", 3),
        search_preview_result("second", "golang"),
    );
    for (scope, literal) in [
        ("popular", "popular"),
        ("all", "all"),
        ("PoPuLaR", "popular"),
        ("aLl", "all"),
    ] {
        let parent = SCOPED_SEARCH.replace("/r/rust/", &format!("/r/{scope}/"));
        let target = SCOPED_PARTIAL.replace("/r/rust/", &format!("/r/{scope}/"));
        let error = err_of(reddit_html::parse_search_partial(
            response(&target, &other_rows),
            &parent,
        ));
        assert!(
            error.contains("did not contain public search results"),
            "{scope}: {error}"
        );

        let html = format!("{other_rows}{}", search_preview_result("literal", literal));
        let page = reddit_html::parse_search_partial(response(&target, &html), &parent).unwrap();
        assert_eq!(page.url, parent);
        assert_eq!(page.threads.len(), 1);
        assert_eq!(page.threads[0].id, "t3_literal");
        assert_eq!(page.threads[0].subreddit, literal);
        assert!(page.more_url.is_none());
    }
}

#[test]
fn search_continuation_scope_is_checked_for_both_marker_and_capture() {
    let card = search_preview_result("last", "rust");
    for (from, to) in [
        ("borrow%20checker", "other"),
        ("/r/rust", "/r/golang"),
        ("/r/rust", ""),
        ("/search/", "/other/"),
        ("sort=new", "sort=top"),
        ("t=week", "t=month"),
        ("cursor=opaque1", "cursor=opaque1&cursor=other"),
        ("cursor=opaque1&", ""),
        ("t=week", "t=week&unsupported=1"),
        ("t=week", "t=week#fragment"),
    ] {
        let invalid = SCOPED_PARTIAL.replace(from, to);
        let html = format!("{card}{}", search_marker(&invalid, ""));
        let page = reddit_html::parse(response_at(SCOPED_SEARCH, &html)).unwrap();
        assert!(page.more_url.is_none(), "advertised {invalid}");
        assert!(
            reddit_html::parse_search_partial(response(&invalid, &card), SCOPED_SEARCH).is_err(),
            "accepted {invalid}"
        );
    }
    let doubled_path = format!("https://www.reddit.com/{SCOPED_PARTIAL}");
    let html = format!("{card}{}", search_marker(&doubled_path, ""));
    let page = reddit_html::parse(response_at(SCOPED_SEARCH, &html)).unwrap();
    assert!(page.more_url.is_none());
    assert!(reddit_html::parse_search_partial(response_at(&doubled_path, &card), SCOPED_SEARCH)
        .is_err());

    for origin in [
        "https://example.com",
        "https://old.reddit.com",
        "https://www.reddit.com:444",
        "https://user@www.reddit.com",
        "http://www.reddit.com",
    ] {
        let invalid = format!("{origin}{SCOPED_PARTIAL}");
        let html = format!("{card}{}", search_marker(&invalid, ""));
        let page = reddit_html::parse(response_at(SCOPED_SEARCH, &html)).unwrap();
        assert!(page.more_url.is_none(), "advertised {invalid}");
        assert!(
            reddit_html::parse_search_partial(response_at(&invalid, &card), SCOPED_SEARCH).is_err(),
            "accepted {invalid}"
        );
    }
    for parent in [
        "https://example.com/r/rust/search/?q=borrow+checker&restrict_sr=on&sort=new&t=week",
        "https://www.reddit.com/r/rust/search/?q=borrow+checker&sort=new&t=week",
        "https://www.reddit.com//r/rust/search/?q=borrow+checker&sort=new&t=week",
        "https://www.reddit.com/r/rust/",
    ] {
        assert!(reddit_html::parse_search_partial(response(SCOPED_PARTIAL, &card), parent).is_err());
    }
}

#[test]
fn search_leaves_unsupported_controls_and_classic_markup_unpaged() {
    let target = GLOBAL_PARTIAL.replace('&', "&amp;");
    let html = format!(
        r#"{}<a rel="next" href="{target}">next</a><faceplate-partial method="POST" src="{target}"></faceplate-partial>"#,
        search_preview_result("first", "rust"),
    );
    assert!(reddit_html::parse(response_at(GLOBAL_SEARCH, &html))
        .unwrap()
        .more_url
        .is_none());
    let classic = format!(
        r#"<div class="search-result-listing">No results</div>{}"#,
        search_marker(GLOBAL_PARTIAL, ""),
    );
    let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &classic)).unwrap();
    assert_eq!(page.layout.as_deref(), Some("classic"));
    assert!(page.more_url.is_none());
}

#[test]
fn search_sort_dropdown_does_not_override_an_empty_classic_search() {
    let html = format!(
        r#"{SEARCH_SORT_DROPDOWN}<div class="search-result-listing">No results</div>{}"#,
        search_marker(GLOBAL_PARTIAL, ""),
    );
    let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    assert_eq!(page.layout.as_deref(), Some("classic"));
    assert!(page.threads.is_empty());
    assert!(page.more_url.is_none());
}

#[test]
fn oversize_classic_search_row_rejects_an_empty_prefix_and_preserves_a_nonempty_one() {
    // The title link is stored as both the permalink and the link URL.
    let slug = "x".repeat(260_000);
    let oversized = format!(
        r#"<div class="search-result-link"><a class="search-title" href="/r/rust/comments/large/{slug}/">Large row</a></div>"#,
    );
    let chrome = format!("{SEARCH_SORT_DROPDOWN}{}", search_marker(GLOBAL_PARTIAL, ""));
    let html = format!("{chrome}{oversized}");
    assert!(err_of(reddit_html::parse(response_at(GLOBAL_SEARCH, &html))).contains("too large"));

    let html = format!(r#"{chrome}<div class="search-result-listing">{oversized}</div>"#);
    assert!(err_of(reddit_html::parse(response_at(GLOBAL_SEARCH, &html))).contains("too large"));

    let small = r#"<div class="search-result-link"><a class="search-title" href="/r/rust/comments/small/story/">Small row</a></div>"#;
    let html = format!("{chrome}{small}{oversized}");
    let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    assert_eq!(page.layout.as_deref(), Some("classic"));
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].id, "t3_small");
    assert!(page.more_url.is_none());
}

#[test]
fn classic_search_distinguishes_empty_results_from_a_row_scan_cutoff() {
    let placeholders = r#"<div class="search-result-link">Pending</div>"#.repeat(100);
    let shell = |rows: &str| format!(r#"<div class="search-result-listing">{rows}</div>"#);
    let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &shell(&placeholders))).unwrap();
    assert_eq!(page.layout.as_deref(), Some("classic"));
    assert!(page.threads.is_empty());
    assert!(page.more_url.is_none());

    let row = r#"<div class="search-result-link"><a class="search-title" href="/r/rust/comments/small/story/">Small row</a></div>"#;
    let html = shell(&format!("{placeholders}{row}"));
    assert!(err_of(reddit_html::parse(response_at(GLOBAL_SEARCH, &html))).contains("row scan limit"));

    let html = shell(&format!("{row}{placeholders}"));
    let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    assert_eq!(page.layout.as_deref(), Some("classic"));
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].id, "t3_small");
    assert!(page.more_url.is_none());
}

#[test]
fn ambiguous_search_cursors_disable_initial_paging_but_reject_fragments() {
    let next = search_marker(&GLOBAL_PARTIAL.replace("opaque1", "opaque2"), "");
    let other = search_marker(&GLOBAL_PARTIAL.replace("opaque1", "opaque3"), "");
    let html = format!(
        "{}{next}{}{other}",
        search_result("first", "rust", 0),
        search_preview_result("second", "golang"),
    );
    let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    assert_eq!(page.url, GLOBAL_SEARCH);
    assert_eq!(page.layout.as_deref(), Some("modern"));
    let ids: Vec<_> = page.threads.iter().map(|thread| thread.id.as_str()).collect();
    assert_eq!(ids, ["t3_first", "t3_second"]);
    assert!(page.more_url.is_none());
    assert!(err_of(reddit_html::parse_search_partial(
        response(GLOBAL_PARTIAL, &html),
        GLOBAL_SEARCH,
    ))
    .contains("ambiguous"));
}

#[test]
fn search_continuation_rejects_a_nonadvancing_cursor() {
    let card = search_preview_result("result", "rust");
    let html = search_marker(
        "/svc/shreddit/search/?t=all&sort=relevance&q=rust+async&cursor=opaque%31",
        &card,
    );
    assert!(err_of(reddit_html::parse_search_partial(
        response(GLOBAL_PARTIAL, &html),
        GLOBAL_SEARCH,
    ))
    .contains("did not advance"));
}

#[test]
fn search_continuation_rejects_empty_and_verification_fragments() {
    let next = search_marker(&GLOBAL_PARTIAL.replace("opaque1", "opaque2"), "");
    let dropdown_with_next = format!("{SEARCH_SORT_DROPDOWN}{next}");
    for html in [
        "",
        "<p>Sign in to continue</p>",
        SEARCH_TABS,
        SEARCH_SORT_DROPDOWN,
        dropdown_with_next.as_str(),
    ] {
        assert!(reddit_html::parse_search_partial(response(GLOBAL_PARTIAL, html), GLOBAL_SEARCH)
            .is_err());
    }
    let verification = format!(
        "<form><input name='js_challenge'></form>{}",
        search_preview_result("result", "rust"),
    );
    let error = err_of(reddit_html::parse_search_partial(
        response(GLOBAL_PARTIAL, &verification),
        GLOBAL_SEARCH,
    ));
    assert!(reddit_html::is_interim(&error));
}

#[test]
fn unique_row_overflow_keeps_the_initial_prefix_but_rejects_fragments() {
    let mut html: String = (0..25)
        .map(|index| search_preview_result(&format!("row{index}"), "rust"))
        .collect();
    html.push_str(&search_result("row0", "rust", 0));
    let next = GLOBAL_PARTIAL.replace("opaque1", "opaque2");
    html.push_str(&search_marker(&next, ""));
    let initial = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    let fragment =
        reddit_html::parse_search_partial(response(GLOBAL_PARTIAL, &html), GLOBAL_SEARCH).unwrap();
    for page in [&initial, &fragment] {
        assert_eq!(page.threads.len(), 25);
        for (index, thread) in page.threads.iter().enumerate() {
            assert_eq!(thread.id, format!("t3_row{index}"));
        }
        assert_eq!(page.more_url.as_deref(), Some(next.as_str()));
    }

    html.push_str(&search_preview_result("overflow", "rust"));
    let prefix = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    assert_eq!(prefix.threads, initial.threads);
    assert!(prefix.more_url.is_none());
    assert!(err_of(reddit_html::parse_search_partial(
        response(GLOBAL_PARTIAL, &html),
        GLOBAL_SEARCH,
    ))
    .contains("25-post page limit"));
}

#[test]
fn aggregate_title_scan_limit_preserves_the_initial_prefix_but_rejects_fragments() {
    // Two lightweight preview cards have no title link yet. Each fits the
    // scan budget alone; together their placeholder nodes exhaust it.
    let placeholder = format!(
        r#"<div data-testid="search-post-with-content-preview">{}</div>"#,
        "<!-- placeholder -->".repeat(9_000),
    );
    let first = search_preview_result("first", "rust");
    let last = search_preview_result("last", "rust");
    let next = GLOBAL_PARTIAL.replace("opaque1", "opaque2");
    let marker = search_marker(&next, "");
    let html = format!("{first}{placeholder}{last}{marker}");
    let initial = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    let fragment =
        reddit_html::parse_search_partial(response(GLOBAL_PARTIAL, &html), GLOBAL_SEARCH).unwrap();
    for page in [initial, fragment] {
        let ids: Vec<_> = page.threads.iter().map(|thread| thread.id.as_str()).collect();
        assert_eq!(ids, ["t3_first", "t3_last"]);
        assert_eq!(page.more_url.as_deref(), Some(next.as_str()));
    }

    let html = format!("{first}{placeholder}{placeholder}{last}{marker}");
    let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].id, "t3_first");
    assert!(page.more_url.is_none());
    assert!(err_of(reddit_html::parse_search_partial(
        response(GLOBAL_PARTIAL, &html),
        GLOBAL_SEARCH,
    ))
    .contains("title scan limit"));

    let html = format!("{SEARCH_TABS}{placeholder}{placeholder}{last}{marker}");
    assert!(err_of(reddit_html::parse(response_at(GLOBAL_SEARCH, &html)))
        .contains("title scan limit"));
}

fn search_result_with_slug(id: &str, slug_bytes: usize) -> String {
    // The permalink appears in two serialized fields.
    let slug = "x".repeat(slug_bytes);
    search_preview_result(id, "rust").replace("/story/", &format!("/{slug}/"))
}

#[test]
fn search_rejects_an_oversized_first_row() {
    let html = search_result_with_slug("oversized", 260_000);
    assert!(err_of(reddit_html::parse(response_at(GLOBAL_SEARCH, &html))).contains("too large"));
    assert!(err_of(reddit_html::parse_search_partial(
        response(GLOBAL_PARTIAL, &html),
        GLOBAL_SEARCH,
    ))
    .contains("too large"));
}

#[test]
fn late_search_byte_overflow_keeps_the_initial_prefix_but_rejects_fragments() {
    let next = GLOBAL_PARTIAL.replace("opaque1", "opaque2");
    let html = format!(
        "{}{}{}{}",
        search_preview_result("first", "rust"),
        search_result_with_slug("oversized", 260_000),
        search_preview_result("last", "rust"),
        search_marker(&next, ""),
    );
    let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].id, "t3_first");
    assert!(page.more_url.is_none());
    assert!(serde_json::to_vec(&page).unwrap().len() <= 500_000);
    assert!(err_of(reddit_html::parse_search_partial(
        response(GLOBAL_PARTIAL, &html),
        GLOBAL_SEARCH,
    ))
    .contains("too large"));
}

#[test]
fn search_byte_budget_applies_to_the_whole_capture() {
    // Both rows fit in isolation but their combined serialized size exceeds the cap.
    let first = search_result_with_slug("first", 130_000);
    let second = search_result_with_slug("second", 130_000);
    let next = GLOBAL_PARTIAL.replace("opaque1", "opaque2");
    let marker = search_marker(&next, "");
    let baseline = reddit_html::parse(response_at(GLOBAL_SEARCH, &format!("{first}{marker}")))
        .unwrap();
    assert_eq!(baseline.threads.len(), 1);
    assert_eq!(baseline.more_url.as_deref(), Some(next.as_str()));

    let html = format!("{first}{second}{marker}");
    let page = reddit_html::parse(response_at(GLOBAL_SEARCH, &html)).unwrap();
    assert_eq!(page.threads, baseline.threads);
    assert!(page.more_url.is_none());
    assert!(serde_json::to_vec(&page).unwrap().len() <= 500_000);
    assert!(err_of(reddit_html::parse_search_partial(
        response(GLOBAL_PARTIAL, &html),
        GLOBAL_SEARCH,
    ))
    .contains("too large"));
}

#[test]
fn listing_continuation_adds_posts_to_the_active_listing() {
    let html = format!(
        "{}{}{}<shreddit-ad-post id=\"t3_ad\"></shreddit-ad-post><faceplate-partial slot=\"load-after\" src=\"/svc/shreddit/community-more-posts/best/?after=next%3D&amp;name=soccer\"></faceplate-partial>",
        post("b1", "soccer", "text", "", ""),
        post("b2", "soccer", "text", "", ""),
        post("x1", "tennis", "text", "", ""),
    );
    let fragment = response("/svc/shreddit/community-more-posts/best/?after=abc&name=soccer", &html);
    let page = reddit_html::parse_listing_partial(fragment, "https://www.reddit.com/r/soccer/?t=day", 25).unwrap();
    assert_eq!(page.url, "https://www.reddit.com/r/soccer/");
    let ids: Vec<_> = page.threads.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["t3_b1", "t3_b2"]);
    assert_eq!(page.more_url.as_deref(), Some("/svc/shreddit/community-more-posts/best/?after=next%3D&name=soccer"));

    let limited = reddit_html::parse_listing_partial(
        response("/svc/shreddit/community-more-posts/best/?name=soccer", &html),
        "https://www.reddit.com/r/soccer/",
        1,
    )
    .unwrap();
    assert_eq!(limited.threads.len(), 1);

    let none = reddit_html::parse_listing_partial(
        response("/svc/shreddit/community-more-posts/best/?name=soccer", "<p>nothing</p>"),
        "https://www.reddit.com/r/soccer/",
        5,
    );
    assert!(none.is_err());
}

#[test]
fn listing_continuation_rejects_overflow_without_silently_advancing() {
    let html = (0..26)
        .map(|index| post(&format!("overflow{index}"), "soccer", "text", "", ""))
        .collect::<String>();
    let result = reddit_html::parse_listing_partial(
        response("/svc/shreddit/community-more-posts/best/?name=soccer&after=cursor", &html),
        "https://www.reddit.com/r/soccer/hot/",
        26,
    );
    match result {
        Err(error) => assert!(error.to_string().contains("25-post page limit")),
        Ok(_) => panic!("overflow fragment should be rejected without advancing"),
    }
}

#[test]
fn popular_feed_continuation_is_bound_to_the_active_aggregate_listing() {
    let html = format!(
        "{}{}",
        post("p1", "soccer", "text", "", ""),
        post("p2", "technology", "text", "", ""),
    );
    let route = "/svc/shreddit/feeds/popular-feed?after=t3_a&cursor=next-page&navigationSessionId=abc123&sort=hot";
    let page = reddit_html::parse_listing_partial(
        response(route, &html),
        "https://www.reddit.com/r/popular/hot/",
        25,
    )
    .unwrap();
    assert_eq!(
        page.threads
            .iter()
            .map(|thread| thread.id.as_str())
            .collect::<Vec<_>>(),
        ["t3_p1", "t3_p2"]
    );
    assert!(reddit_html::parse_listing_partial(
        response(route, &html),
        "https://www.reddit.com/r/soccer/hot/",
        25,
    )
    .is_err());
}

#[test]
fn only_popular_listing_follows_the_observed_feed_continuation() {
    let path = "/svc/shreddit/feeds/popular-feed?after=t3_a&cursor=next-page&navigationSessionId=abc123&sort=hot";
    let html = format!(
        "<faceplate-partial slot=\"load-after\" src=\"{path}\"></faceplate-partial>{}",
        post("p1", "soccer", "text", "", "")
    );
    let popular =
        reddit_html::parse(response("/r/popular/hot/", &html)).unwrap();
    assert_eq!(popular.more_url.as_deref(), Some(path));

    let soccer = reddit_html::parse(response("/r/soccer/hot/", &html)).unwrap();
    assert!(soccer.more_url.is_none());
    assert!(reddit_html::parse(response("/r/popular/top/", &html)).is_err());

    let unsupported = format!(
        "<faceplate-partial slot=\"load-after\" src=\"/svc/shreddit/feeds/home-feed?cursor=x\"></faceplate-partial>{}",
        post("p2", "soccer", "text", "", "")
    );
    let error = match reddit_html::parse(response("/r/popular/hot/", &unsupported)) {
        Ok(_) => panic!("unsupported popular continuation should fail explicitly"),
        Err(error) => error,
    };
    assert!(error
        .to_string()
        .contains("Popular listing exposed an unsupported continuation"));
}

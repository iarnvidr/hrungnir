use reddit_offline::{comment_pages::merge_page, Comment, Thread};

fn c(id: &str, parent: &str) -> Comment {
    Comment { id: id.into(), parent_id: parent.into(), ..Comment::default() }
}
fn thread() -> Thread {
    Thread { id: "t3_post".into(), subreddit: "test".into(), title: "title".into(), body: String::new(), captured_at: 1,
        comments: vec![c("t1_parent", "t3_post")], missing: vec![], permalink: None, link_url: None,
        thumbnail_url: None, flair: None, source: None, comments_status: None, comment_count: Some(900), media_urls: vec![] }
}

#[test]
fn first_root_reply_updates_not_loaded_status() {
    let mut t = thread();
    t.comments_status = Some("not_loaded".into());

    let id = t.id.clone();
    assert_eq!(merge_page(&mut t, &id, vec![c("t1_reply", "t3_post")]).unwrap(), 1);
    assert_eq!(t.comments_status.as_deref(), Some("partial_proxy"));
    assert_eq!(t.comments.last().unwrap().id, "t1_reply");
}

#[test]
fn accepts_descendants_after_walking_to_root() {
    let mut t = thread();
    assert_eq!(merge_page(&mut t, "t1_parent", vec![c("t1_child", "t1_parent"), c("t1_grand", "t1_child")]).unwrap(), 2);
}

#[test]
fn rejects_unrelated_branch_and_missing_ancestry_atomically() {
    for fragment in [vec![c("t1_other", "t3_post")], vec![c("t1_orphan", "t1_unknown")]] {
        let mut t = thread();
        let before = t.comments.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert!(merge_page(&mut t, "t1_parent", fragment).is_err());
        assert_eq!(t.comments.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), before);
    }
}

#[test]
fn rejects_cycle() {
    let mut t = thread();
    assert!(merge_page(&mut t, "t1_parent", vec![c("t1_a", "t1_b"), c("t1_b", "t1_a")]).is_err());
}

#[test]
fn rejects_duplicate_ids_atomically() {
    let mut t = thread();
    let before = serde_json::to_string(&t).unwrap();
    let mut later = c("t1_new", "t1_parent");
    later.body = "later representation".into();
    assert!(merge_page(
        &mut t,
        "t1_parent",
        vec![c("t1_new", "t1_parent"), later],
    )
    .unwrap_err()
    .to_string()
    .contains("duplicate comment IDs"));
    assert_eq!(serde_json::to_string(&t).unwrap(), before);
}

#[test]
fn rejects_reparenting_cached_comment_atomically() {
    let mut t = thread();
    let before = serde_json::to_string(&t).unwrap();
    assert!(merge_page(&mut t, "t1_parent", vec![c("t1_parent", "t3_elsewhere")]).is_err());
    assert_eq!(serde_json::to_string(&t).unwrap(), before);
}

#[test]
fn rejects_reparenting_cached_descendant_within_requested_branch() {
    let mut t = thread();
    t.comments.push(c("t1_descendant", "t1_parent"));
    t.comments.push(c("t1_sibling", "t1_parent"));
    let before = serde_json::to_string(&t).unwrap();
    let error = merge_page(
        &mut t,
        "t1_parent",
        vec![c("t1_descendant", "t1_sibling")],
    )
    .unwrap_err();
    assert!(error.to_string().contains("changes a cached comment parent"));
    assert_eq!(serde_json::to_string(&t).unwrap(), before);
}

#[test]
fn rejects_legacy_roots_and_conflicting_source_parents_without_appending() {
    for source_parent in [None, Some("t1_elsewhere"), Some("t1_p")] {
        let mut t = thread();
        let mut child = c("t1_child", "t3_post");
        child.source_parent_id = source_parent.map(str::to_owned);
        t.comments.push(child);
        let before = serde_json::to_string(&t).unwrap();
        let new_parent = if source_parent == Some("t1_p") { "t1_elsewhere" } else { "t1_p" };
        let error = merge_page(
            &mut t, "t1_parent", vec![c(new_parent, "t1_parent"), c("t1_child", new_parent)],
        ).unwrap_err();
        assert!(error.to_string().contains("changes a cached comment parent"));
        assert_eq!(serde_json::to_string(&t).unwrap(), before);
    }
}

#[test]
fn repeating_a_fallback_does_not_supply_its_missing_ancestor() {
    let mut t = thread();
    let mut child = c("t1_child", "t3_post");
    child.source_parent_id = Some("t1_p".into());
    t.comments.push(child);
    let before = serde_json::to_string(&t).unwrap();
    let error = merge_page(&mut t, "t3_post", vec![c("t1_child", "t1_p")]).unwrap_err();
    assert!(error.to_string().contains("unresolved"));
    assert_eq!(serde_json::to_string(&t).unwrap(), before);
}

#[test]
fn resolving_a_fallback_cannot_introduce_a_cycle_or_bypass_branch_scope() {
    let mut t = thread();
    let mut child = c("t1_child", "t3_post");
    child.source_parent_id = Some("t1_p".into());
    t.comments.push(child);
    let before = serde_json::to_string(&t).unwrap();
    for (p_parent, error) in [
        ("t1_child", "cyclic ancestry"),
        ("t3_post", "outside requested branch"),
    ] {
        // Merely adding P proposes the repair; C need not be repeated in the delta.
        assert!(merge_page(&mut t, "t1_parent", vec![c("t1_p", p_parent)])
            .unwrap_err().to_string().contains(error));
        assert_eq!(serde_json::to_string(&t).unwrap(), before);
    }
    assert_eq!(merge_page(&mut t, "t1_parent", vec![c("t1_p", "t1_parent")]).unwrap(), 1);
    assert_eq!(t.comments[1], c("t1_child", "t1_p"));
}

#[test]
fn replay_keeps_cached_comment_representation_and_appends_only_unseen_ids() {
    let mut t = thread();
    let mut original = c("t1_child", "t1_parent");
    original.body = "original body".into();
    original.author = Some("original author".into());
    original.author_flair = Some("original flair".into());
    assert_eq!(
        merge_page(&mut t, "t1_parent", vec![original.clone()]).unwrap(),
        1
    );

    let mut changed = original.clone();
    changed.body = "changed body".into();
    changed.author = None;
    changed.author_flair = Some("changed flair".into());
    assert_eq!(
        merge_page(&mut t, "t1_parent", vec![changed.clone()]).unwrap(),
        0
    );
    assert_eq!(t.comments[1], original);

    let next = c("t1_next", "t1_child");
    assert_eq!(
        merge_page(&mut t, "t1_parent", vec![changed, next.clone()]).unwrap(),
        1
    );
    assert_eq!(t.comments, vec![c("t1_parent", "t3_post"), original, next]);
}

#[test]
fn failed_merge_leaves_cached_thread_unchanged() {
    let mut t = thread();
    let before = t.comments.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    assert!(merge_page(&mut t, "t1_parent", vec![c("t1_good", "t1_parent"), c("t1_bad", "t1_missing")]).is_err());
    assert_eq!(t.comments.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), before);
}

#[test]
fn source_total_is_distinct_from_downloaded_count() {
    let mut t = thread();
    merge_page(&mut t, "t1_parent", vec![c("t1_child", "t1_parent")]).unwrap();
    assert_eq!(t.comment_count, Some(900));
    assert_eq!(t.comments.len(), 2);
}

use reddit_offline::{comment_pages::merge_page, Comment, Thread};

fn c(id: &str, parent: &str) -> Comment {
    Comment { id: id.into(), parent_id: parent.into(), body: String::new(), author: None, author_flair: None }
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

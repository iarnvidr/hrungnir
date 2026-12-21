use reddit_offline::{Cache, Thread};
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "hrungnir-cli-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn run_cli(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_reddit-offline"))
        .arg("--cli")
        .arg("--data-dir")
        .arg(root)
        .args(args)
        .env_remove("DISPLAY")
        .output()
        .unwrap()
}
fn cli(root: &Path, args: &[&str]) -> serde_json::Value {
    let result = run_cli(root, args);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}
#[test]
fn offline_saves_are_separate_from_the_evicted_discussion() {
    let temp = Temp::new();
    let root = &temp.0;
    let mut cache = Cache::open(root.join("cache.sqlite")).unwrap();
    let mut t: Thread = serde_json::from_str(include_str!("../fixtures/thread.json")).unwrap();
    t.source = Some("proxy".into());
    t.link_url = Some("https://example.org/story".into());
    t.media_urls = vec!["https://i.redd.it/example.jpg".into()];
    t.captured_at = 1;
    cache.import(&t, 100000).unwrap();
    let media = root.join("media").join(&t.id);
    std::fs::create_dir_all(&media).unwrap();
    assert!(!run_cli(root, &["library", "save-media", &t.id]).status.success());
    std::fs::write(media.join("image.jpg"), b"local jpeg").unwrap();
    let manifest = serde_json::json!({"sources":reddit_offline::media::sources(&t),"files":["image.jpg"]});
    std::fs::write(media.join("complete.json"), manifest.to_string()).unwrap();
    let articles = root.join("articles");
    std::fs::create_dir_all(&articles).unwrap();
    let path = articles.join(format!("{}.json", t.id));
    std::fs::write(&path, r#"{"source":"https://example.com/other","title":"Wrong","body":"Wrong"}"#).unwrap();
    assert!(!run_cli(root, &["library", "save-article", &t.id]).status.success());
    std::fs::write(&path, r#"{"source":"https://example.org/story","title":"News","body":"Saved article text"}"#).unwrap();
    let article = cli(root, &["library", "save-article", &t.id, "Reading"]);
    let image = cli(root, &["library", "save-media", &t.id]);
    assert_eq!(image, cli(root, &["library", "save-media", &t.id]));
    assert_ne!(image, article);
    assert!(!cache.is_protected(&t.id).unwrap());
    assert_eq!(cache.saved_items().unwrap().len(), 2);
    let mut next = cache.read(&t.id).unwrap().unwrap();
    next.id = "t3_next".into();
    next.comments[0].parent_id = next.id.clone();
    cache.import(&next, serde_json::to_vec(&next).unwrap().len() as u64).unwrap();
    assert!(cache.read(&t.id).unwrap().is_none());
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir_all(media).unwrap();
    let saved = cli(root, &["read", article["saved"].as_str().unwrap()]);
    assert!(saved["body"].as_str().unwrap().contains("Saved article text"));
    let file = root.join("media").join(image["saved"].as_str().unwrap()).join("image.jpg");
    assert_eq!(std::fs::read(file).unwrap(), b"local jpeg");
    assert_eq!(cache.prune(i64::MAX).unwrap(), 1);
    assert_eq!(cache.list().unwrap().len(), 2);
}

#[test]
fn headless_cli_saves_searches_groups_and_roundtrips_the_library() {
    let temp = Temp::new();
    let first = temp.0.join("first");
    std::fs::create_dir(&first).unwrap();
    let mut thread: Thread = serde_json::from_str(include_str!("../fixtures/thread.json")).unwrap();
    thread.title = "Cli library needle".into();
    Cache::open(first.join("cache.sqlite"))
        .unwrap()
        .import(&thread, 1024 * 1024)
        .unwrap();
    assert_eq!(
        cli(&first, &["library", "save", "t3_fixture", "Reading"])["keep_forever"],
        true
    );
    assert_eq!(cli(&first, &["search", "needle"])[0]["id"], "t3_fixture");
    let group = temp.0.join("group.json");
    std::fs::write(&group,r#"{"id":"sport","name":"Sport","subreddits":["soccer"],"post_cache_hours":72,"watched_media_hours":24}"#).unwrap();
    assert_eq!(
        cli(&first, &["groups", "put", group.to_str().unwrap()])[0]["name"],
        "Sport"
    );
    let archive = temp.0.join("library.zip");
    cli(&first, &["library", "export", archive.to_str().unwrap()]);
    let second = temp.0.join("second");
    cli(&second, &["library", "import", archive.to_str().unwrap()]);
    let library = cli(&second, &["library", "list"]);
    assert_eq!(library["items"][0]["thread"]["title"], "Cli library needle");
    assert_eq!(library["groups"][0]["id"], "sport");
    assert!(Cache::open(second.join("cache.sqlite"))
        .unwrap()
        .is_protected("t3_fixture")
        .unwrap());
}
#[test]
fn failed_library_zip_preflight_leaves_expired_thread_intact() {
    let temp = Temp::new();
    let mut thread: Thread = serde_json::from_str(include_str!("../fixtures/thread.json")).unwrap();
    thread.captured_at = 0;
    thread.source = Some("linked".into());
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    cache.set_post_cache_hours(1).unwrap();
    cache.import(&thread, 1024 * 1024).unwrap();

    let archive = temp.0.join("invalid.zip");
    std::fs::write(&archive, b"not a ZIP archive").unwrap();
    // A malformed input for import is also an existing destination for export.
    let fresh = temp.0.join("fresh");
    for action in ["import", "export"] {
        let args = ["library", action, archive.to_str().unwrap()];
        assert!(!run_cli(&temp.0, &args).status.success(), "library {action}");
        assert_eq!(cache.read(&thread.id).unwrap().as_ref(), Some(&thread));
        assert!(!run_cli(&fresh, &args).status.success(), "library {action}");
        assert!(!fresh.join("cache.sqlite").exists());
    }
    // Confirm the retained thread really is eligible for ordinary expiration.
    assert_eq!(cache.expire_post_cache(3601).unwrap(), 1);
}
#[test]
fn html_bookmarks_import_without_network_and_are_exportable() {
    let temp = Temp::new();
    let root = temp.0.join("data");
    let file = temp.0.join("bookmarks.html");
    std::fs::write(&file,"<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><DT><A HREF='https://example.org/story'>A saved article</A></DL>").unwrap();
    let result = cli(
        &root,
        &["import", "links", file.to_str().unwrap(), "Articles"],
    );
    assert_eq!(result["downloads_started"], 0);
    let library = cli(&root, &["library", "list"]);
    assert_eq!(library["items"][0]["thread"]["title"], "A saved article");
    assert_eq!(library["items"][0]["thread"]["source"], "linked_bookmark");
    let exported = temp.0.join("links.json");
    cli(
        &root,
        &["library", "export-links", exported.to_str().unwrap()],
    );
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(exported).unwrap()).unwrap();
    assert_eq!(value["items"][0]["url"], "https://example.org/story");
}

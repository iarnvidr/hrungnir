use reddit_offline::{library_bundle, organization::SubredditGroup, Cache, Comment, Thread};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let mut b = [0; 8];
        getrandom::fill(&mut b).unwrap();
        let p = std::env::temp_dir().join(format!("library-test-{:x}", u64::from_ne_bytes(b)));
        fs::create_dir(&p).unwrap();
        Self(p.canonicalize().unwrap())
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture() -> Thread {
    serde_json::from_str(include_str!("../fixtures/thread.json")).unwrap()
}
#[test]
fn offline_discussions_require_a_capture_and_respect_existing_library_choices() {
    let temp = Temp::new();
    let path = temp.0.join("cache.sqlite");
    let mut cache = Cache::open(&path).unwrap();
    let mut thread = fixture();
    thread.media_urls = vec!["https://i.redd.it/synthetic.jpg".into()];
    assert!(cache.save_offline_post(&thread.id).is_err());
    let mut stub = fixture();
    stub.comments.clear();
    stub.comments_status = Some("not_loaded".into());
    cache.import(&stub, 1024 * 1024).unwrap();
    assert!(cache.save_offline_post(&thread.id).is_err());
    cache.import(&thread, 1024 * 1024).unwrap();
    let n = cache.save_offline_post(&thread.id).unwrap();
    assert_eq!(n, thread.comments.len());
    drop(cache);
    let cache = Cache::open(path).unwrap();
    let saved = cache.saved_items().unwrap();
    assert_eq!(saved[0].collection, "Offline");
    assert!(!saved[0].keep_forever);
    let old = cache.save_item(&thread.id, "post", "Travel", true).unwrap();
    cache.save_offline_post(&thread.id).unwrap();
    assert_eq!(cache.saved_items().unwrap(), vec![old]);
}

#[test]
fn saved_library_roundtrip_preserves_metadata_media_and_source() {
    let temp = Temp::new();
    let source = temp.0.join("source");
    fs::create_dir(&source).unwrap();
    let mut cache = Cache::open(source.join("cache.sqlite")).unwrap();
    let mut t = fixture();
    t.media_urls = vec!["https://i.redd.it/synthetic.jpg".into()];
    t.link_url = None;
    t.source = Some("proxy".into());
    cache.import(&t, 1024 * 1024).unwrap();
    let saved = cache.save_item(&t.id, "image", "Examples", true).unwrap();
    let dir = source.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("image.jpg"), b"synthetic media bytes").unwrap();
    fs::write(
        dir.join("complete.json"),
        serde_json::to_vec(&serde_json::json!({"sources":t.media_urls,"files":["image.jpg"]}))
            .unwrap(),
    )
    .unwrap();
    let archive = temp.0.join("library.zip");
    library_bundle::export(&source, &archive).unwrap();
    let target = temp.0.join("target");
    library_bundle::import(&target, &archive).unwrap();
    let imported = Cache::open(target.join("cache.sqlite")).unwrap();
    assert_eq!(imported.read(&t.id).unwrap().unwrap(), t);
    assert_eq!(
        serde_json::to_value(imported.saved_items().unwrap()).unwrap(),
        serde_json::to_value(vec![saved]).unwrap()
    );
    assert_eq!(
        fs::read(target.join("media").join(&t.id).join("image.jpg")).unwrap(),
        b"synthetic media bytes"
    );
    library_bundle::import(&target, &archive).unwrap();
    fs::write(
        target.join("media").join(&t.id).join("image.jpg"),
        b"existing modified content",
    )
    .unwrap();
    assert!(library_bundle::import(&target, &archive).is_err());
    assert_eq!(
        fs::read(target.join("media").join(&t.id).join("image.jpg")).unwrap(),
        b"existing modified content"
    );
}
const GALLERY_FILES: [(&str, &[u8]); 3] = [
    ("first.jpg", b"first gallery image"),
    ("second.jpg", b"second gallery image"),
    (
        "complete.json",
        br#"{"sources":["https://i.redd.it/one.jpg","https://i.redd.it/two.jpg"],"files":["first.jpg","second.jpg"]}"#,
    ),
];

fn gallery(id: &str) -> Thread {
    let mut t = fixture();
    t.id = id.into();
    t.comments.clear();
    t.missing.clear();
    t.link_url = None;
    t.media_urls = vec![
        "https://i.redd.it/one.jpg".into(),
        "https://i.redd.it/two.jpg".into(),
    ];
    t.source = Some("proxy".into());
    t
}

fn save_gallery(root: &Path, cache: &mut Cache, id: &str) -> Thread {
    let t = gallery(id);
    cache.import(&t, 1024 * 1024).unwrap();
    cache.save_item(id, "post", "Backup", true).unwrap();
    let dir = root.join("media").join(id);
    fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in GALLERY_FILES {
        fs::write(dir.join(name), bytes).unwrap();
    }
    t
}

fn assert_no_stage(root: &Path) {
    for entry in fs::read_dir(root).unwrap() {
        assert!(!entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".library-"));
    }
}

#[test]
fn never_downloaded_saved_items_roundtrip_as_metadata() {
    let temp = Temp::new();
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    let mut explicit = fixture();
    explicit.media_urls = vec!["https://i.redd.it/synthetic.jpg".into()];
    explicit.source = Some("proxy".into());
    let mut inferred = gallery("t3_inferred");
    inferred.media_urls.clear();
    inferred.link_url = Some("https://i.redd.it/inferred.jpg".into());
    let mut filtered = gallery("t3_filtered");
    filtered.media_urls = vec!["not a valid media URL".into()];
    let mut linked = gallery("t3_linked");
    linked.media_urls.clear();
    linked.link_url = Some("https://example.org/picture.png".into());
    linked.source = Some("linked".into());
    let mut bookmark = gallery("t3_bookmark");
    bookmark.media_urls.clear();
    bookmark.link_url = Some("https://example.org/picture.png".into());
    bookmark.source = Some("linked_bookmark".into());
    let items = [
        (&explicit, "post"),
        (&inferred, "post"),
        (&filtered, "post"),
        (&linked, "image"),
        (&bookmark, "article"),
    ];
    for (thread, kind) in items {
        cache.import(thread, 1024 * 1024).unwrap();
        cache.save_item(&thread.id, kind, "Library", true).unwrap();
    }
    assert!(!temp.0.join("media").exists());

    let archive = temp.0.join("metadata.zip");
    let result = library_bundle::export(&temp.0, &archive).unwrap();
    assert_eq!(result["media"].as_u64(), Some(0));
    let mut zip = ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
    assert_eq!(zip.len(), 1);
    assert_eq!(zip.by_index(0).unwrap().name(), "manifest.json");

    let target = temp.0.join("restored");
    library_bundle::import(&target, &archive).unwrap();
    let restored = Cache::open(target.join("cache.sqlite")).unwrap();
    assert_eq!(restored.saved_items().unwrap(), cache.saved_items().unwrap());
    for (thread, _) in items {
        assert_eq!(restored.read(&thread.id).unwrap().as_ref(), Some(thread));
        assert!(!target.join("media").join(&thread.id).exists());
    }
}

#[cfg(unix)]
#[test]
fn export_rejects_symlink_completion_marker_even_when_dangling() {
    use std::os::unix::fs::symlink;

    let temp = Temp::new();
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    let t = save_gallery(&temp.0, &mut cache, "t3_gallery");
    let marker = temp.0.join("media").join(&t.id).join("complete.json");
    fs::remove_file(&marker).unwrap();
    let outside = temp.0.join("elsewhere.json");
    symlink(&outside, &marker).unwrap();
    let archive = temp.0.join("backup.zip");
    for dangling in [true, false] {
        if !dangling {
            fs::write(&outside, GALLERY_FILES[2].1).unwrap();
        }
        let error = library_bundle::export(&temp.0, &archive)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&t.id) && error.contains("complete.json") && error.contains("symlink"),
            "{error}"
        );
        assert!(!archive.exists());
    }
    assert_no_stage(&temp.0);
}

#[test]
fn export_rejects_missing_listed_files_and_nonregular_media() {
    let temp = Temp::new();
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    let t = save_gallery(&temp.0, &mut cache, "t3_gallery");
    let dir = temp.0.join("media").join(&t.id);
    let archive = temp.0.join("backup.zip");

    // A listed poster is required for backup even when playback can skip it.
    let poster = ("first.jpg.poster.jpg", b"poster bytes".as_slice());
    let marker = serde_json::to_vec(&serde_json::json!({
        "sources": t.media_urls,
        "files": ["first.jpg", "second.jpg", poster.0],
    }))
    .unwrap();
    fs::write(dir.join("complete.json"), &marker).unwrap();
    fs::write(dir.join(poster.0), poster.1).unwrap();

    for (name, bytes) in [
        GALLERY_FILES[0],
        poster,
        ("complete.json", marker.as_slice()),
    ] {
        let path = dir.join(name);
        fs::remove_file(&path).unwrap();
        if name != "complete.json" {
            let error = library_bundle::export(&temp.0, &archive)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(&t.id) && error.contains(name) && error.contains("missing"),
                "{error}"
            );
            assert!(!archive.exists());
        }

        // A directory is not a readable media file, even when running as root.
        fs::create_dir(&path).unwrap();
        let error = library_bundle::export(&temp.0, &archive)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(name) && error.contains("not a regular file"),
            "{error}"
        );
        assert!(!archive.exists());
        fs::remove_dir(&path).unwrap();
        fs::write(&path, bytes).unwrap();
    }
    library_bundle::export(&temp.0, &archive).unwrap();
    assert_no_stage(&temp.0);
}

#[test]
fn legacy_archive_can_omit_remote_media_and_be_reexported() {
    let temp = Temp::new();
    let archive = temp.0.join("legacy.zip");
    let t = gallery("t3_unbundled");
    let bytes = serde_json::to_vec(&serde_json::json!({
        "schema": 1,
        "groups": [],
        "items": [{"id":t.id,"kind":"post","collection":"Library","keep_forever":true,"saved_at":100}],
        "threads": [t],
        "media": {},
    }))
    .unwrap();
    write_archive(&archive, &[("manifest.json", &bytes)]);
    let target = temp.0.join("target");
    let dir = target.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("first.jpg"), b"not managed by this bundle").unwrap();
    library_bundle::import(&target, &archive).unwrap();
    let cache = Cache::open(target.join("cache.sqlite")).unwrap();
    assert_eq!(cache.read(&t.id).unwrap().as_ref(), Some(&t));
    assert_eq!(
        fs::read(dir.join("first.jpg")).unwrap(),
        b"not managed by this bundle"
    );
    assert!(!dir.join("complete.json").exists());

    let reexport = target.join("reexport.zip");
    let result = library_bundle::export(&target, &reexport).unwrap();
    assert_eq!(result["media"].as_u64(), Some(0));
}

#[test]
fn reimport_repairs_only_missing_files_and_is_idempotent() {
    let temp = Temp::new();
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    let t = save_gallery(&temp.0, &mut cache, "t3_gallery");
    let archive = temp.0.join("backup.zip");
    library_bundle::export(&temp.0, &archive).unwrap();
    let target = temp.0.join("restored");
    library_bundle::import(&target, &archive).unwrap();
    let cache = Cache::open(target.join("cache.sqlite")).unwrap();
    let saved = cache.saved_items().unwrap();
    let dir = target.join("media").join(&t.id);
    let unrelated = dir.join("unlisted.bin");
    fs::write(&unrelated, b"leave alone").unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    for missing in [
        &["second.jpg"][..],
        &["second.jpg", "complete.json"],
        &["complete.json"],
        &[], // An unchanged reimport should not rewrite any existing files.
    ] {
        let mut kept = Vec::new();
        for (name, _) in GALLERY_FILES {
            let path = dir.join(name);
            if missing.contains(&name) {
                fs::remove_file(path).unwrap();
            } else {
                let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
                file.set_times(fs::FileTimes::new().set_modified(old))
                    .unwrap();
                kept.push((path, file.metadata().unwrap().modified().unwrap()));
            }
        }
        library_bundle::import(&target, &archive).unwrap();
        for (name, bytes) in GALLERY_FILES {
            assert_eq!(fs::read(dir.join(name)).unwrap(), bytes);
        }
        for (path, modified) in kept {
            assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), modified);
        }
        assert_eq!(fs::read(&unrelated).unwrap(), b"leave alone");
        assert_eq!(cache.read(&t.id).unwrap().as_ref(), Some(&t));
        assert_eq!(cache.saved_items().unwrap(), saved);
        assert_no_stage(&target);
    }
}

#[test]
fn reimport_conflict_leaves_partial_files_and_database_unchanged() {
    let temp = Temp::new();
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    let t = save_gallery(&temp.0, &mut cache, "t3_gallery");
    let new = save_gallery(&temp.0, &mut cache, "t3_another");
    let archive = temp.0.join("backup.zip");
    library_bundle::export(&temp.0, &archive).unwrap();
    let target = temp.0.join("partial");
    let dir = target.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    let mut cache = Cache::open(target.join("cache.sqlite")).unwrap();
    let mut local = gallery(&t.id);
    local.title = "Local title".into();
    cache.import(&local, 1024 * 1024).unwrap();
    let saved = cache
        .save_item(&t.id, "post", "Local collection", true)
        .unwrap();
    for (name, bytes) in [
        ("second.jpg", b"edited gallery image".as_slice()), // Same length as the archive's asset.
        ("complete.json", b"local marker".as_slice()),
    ] {
        // Missing files inspected before the conflict must not be published.
        let conflict = dir.join(name);
        fs::write(&conflict, bytes).unwrap();
        let error = library_bundle::import(&target, &archive)
            .unwrap_err()
            .to_string();
        assert!(error.contains("conflicts") && error.contains(name), "{error}");
        assert_eq!(fs::read(&conflict).unwrap(), bytes);
        fs::remove_file(&conflict).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        assert!(!target.join("media").join(&new.id).exists());
        assert_eq!(cache.read(&t.id).unwrap().as_ref(), Some(&local));
        assert!(cache.read(&new.id).unwrap().is_none());
        assert_eq!(
            cache.saved_items().unwrap().as_slice(),
            std::slice::from_ref(&saved)
        );
        assert_no_stage(&target);
    }
}

#[test]
fn reimport_rejects_directory_at_media_file_destination() {
    let temp = Temp::new();
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    let t = save_gallery(&temp.0, &mut cache, "t3_gallery");
    let archive = temp.0.join("backup.zip");
    library_bundle::export(&temp.0, &archive).unwrap();
    let target = temp.0.join("partial");
    let dir = target.join("media").join(&t.id);
    let conflict = dir.join("second.jpg");
    fs::create_dir_all(&conflict).unwrap();
    let sentinel = conflict.join("keep.txt");
    fs::write(&sentinel, b"leave alone").unwrap();

    let error = library_bundle::import(&target, &archive)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("second.jpg") && error.contains("not a regular file"),
        "{error}"
    );
    assert_eq!(fs::read(&sentinel).unwrap(), b"leave alone");
    assert!(!dir.join("first.jpg").exists());
    assert!(!dir.join("complete.json").exists());
    assert!(!target.join("cache.sqlite").exists());
    assert_no_stage(&target);
}

#[cfg(unix)]
#[test]
fn reimport_rejects_dangling_media_paths_without_creating_a_database() {
    use std::os::unix::fs::symlink;

    let temp = Temp::new();
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    let t = save_gallery(&temp.0, &mut cache, "t3_gallery");
    let archive = temp.0.join("backup.zip");
    library_bundle::export(&temp.0, &archive).unwrap();
    let target = temp.0.join("partial");
    let dir = target.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    let outside = temp.0.join("outside");
    let dangling = dir.join("second.jpg");
    symlink(&outside, &dangling).unwrap();
    let error = library_bundle::import(&target, &archive)
        .unwrap_err()
        .to_string();
    assert!(error.contains("symlink"), "{error}");
    assert_eq!(fs::read_link(&dangling).unwrap(), outside);
    assert!(!outside.exists());
    assert!(!dir.join("first.jpg").exists());
    assert!(!dir.join("complete.json").exists());
    assert!(!target.join("cache.sqlite").exists());
    assert_no_stage(&target);
}

#[test]
fn reimport_rolls_back_repaired_files_and_new_directories_on_db_failure() {
    let temp = Temp::new();
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    let t = save_gallery(&temp.0, &mut cache, "t3_gallery");
    let new = save_gallery(&temp.0, &mut cache, "t3_another");
    let archive = temp.0.join("backup.zip");
    let group = SubredditGroup {
        id: "archive".into(),
        name: "Archive".into(),
        subreddits: vec![t.subreddit.clone()],
        post_cache_hours: Some(48),
        watched_media_hours: Some(24),
    };
    cache.put_group(&group).unwrap();
    library_bundle::export(&temp.0, &archive).unwrap();

    let target = temp.0.join("partial");
    let dir = target.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    let db_path = target.join("cache.sqlite");
    let mut cache = Cache::open(&db_path).unwrap();
    let mut local = gallery(&t.id);
    local.title = "Local title".into();
    cache.import(&local, 1024 * 1024).unwrap();
    let saved = cache.save_item(&local.id, "post", "Local", true).unwrap();
    fs::write(dir.join("first.jpg"), GALLERY_FILES[0].1).unwrap();
    fs::write(dir.join("local.bin"), b"unlisted bytes").unwrap();
    // Reject the saved-item write, after groups and threads have been written
    // to the real SQLite transaction. No timing or permission tricks needed.
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER reject_restore BEFORE INSERT ON saved_items
             BEGIN SELECT RAISE(ABORT, 'test restore rejected'); END;",
        )
        .unwrap();
    let error = library_bundle::import(&target, &archive)
        .unwrap_err()
        .to_string();
    assert!(error.contains("test restore rejected"), "{error}");
    assert_eq!(fs::read(dir.join("first.jpg")).unwrap(), GALLERY_FILES[0].1);
    assert_eq!(fs::read(dir.join("local.bin")).unwrap(), b"unlisted bytes");
    assert!(!dir.join("second.jpg").exists());
    assert!(!dir.join("complete.json").exists());
    assert!(!target.join("media").join(&new.id).exists());
    assert!(cache.groups().unwrap().is_empty());
    assert_eq!(cache.read(&t.id).unwrap().as_ref(), Some(&local));
    assert!(cache.read(&new.id).unwrap().is_none());
    assert_eq!(cache.saved_items().unwrap(), vec![saved]);
    assert_no_stage(&target);
}

#[test]
fn schema_one_export_omits_source_parent_id_only_from_archive() {
    let temp = Temp::new();
    let cache_path = temp.0.join("cache.sqlite");
    let mut cache = Cache::open(&cache_path).unwrap();
    let mut t = fixture();
    let fallback_index = t.comments.len();
    t.comments.push(Comment {
        id: "t1_fallback".into(),
        parent_id: t.id.clone(),
        source_parent_id: Some("t1_uncached".into()),
        score: None,
        created: None,
        video_url: None,
        body: "A reply whose source parent is not cached.".into(),
        author: Some("example".into()),
        author_flair: Some("Example flair".into()),
    });
    cache.import(&t, 1024 * 1024).unwrap();
    cache.save_item(&t.id, "post", "Library", true).unwrap();
    drop(cache);

    let archive_path = temp.0.join("library.zip");
    library_bundle::export(&temp.0, &archive_path).unwrap();
    let mut zip = ZipArchive::new(fs::File::open(&archive_path).unwrap()).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
    assert_eq!(manifest["schema"], serde_json::json!(1));

    // Compare the raw JSON so a missing field is distinguished from null.
    let mut expected = serde_json::to_value(&t).unwrap();
    assert_eq!(
        expected["comments"][fallback_index]
            .as_object_mut()
            .unwrap()
            .remove("source_parent_id"),
        Some(serde_json::json!("t1_uncached"))
    );
    assert_eq!(manifest["threads"], serde_json::json!([expected]));

    let cached = Cache::open(&cache_path).unwrap().read(&t.id).unwrap();
    assert_eq!(cached.as_ref(), Some(&t));
}

#[test]
fn schema_one_import_rejects_source_parent_id_before_staging() {
    let temp = Temp::new();
    let archive = temp.0.join("library.zip");
    let mut t = fixture();
    t.comments[0].body = "Comment text may mention source_parent_id.".into();
    t.comments[0].author = Some("example".into());
    let mut manifest = serde_json::json!({
        "schema": 1,
        "groups": [],
        "items": [{"id": t.id, "kind": "post", "collection": "Library",
                   "keep_forever": true, "saved_at": 100}],
        "threads": [t],
        "media": {},
    });
    let write_manifest = |manifest: &serde_json::Value| {
        let bytes = serde_json::to_vec(manifest).unwrap();
        write_archive(&archive, &[("manifest.json", &bytes)]);
    };

    // Without the cache-only key, the same archive is valid. Other optional
    // comment fields may still be explicitly null.
    manifest["threads"][0]["comments"][0]["author_flair"] = serde_json::Value::Null;
    write_manifest(&manifest);
    let valid_target = temp.0.join("valid");
    library_bundle::import(&valid_target, &archive).unwrap();
    let restored = Cache::open(valid_target.join("cache.sqlite"))
        .unwrap()
        .read(&t.id)
        .unwrap();
    assert_eq!(restored.as_ref(), Some(&t));

    let target = temp.0.join("rejected");
    for value in [serde_json::json!("t1_uncached"), serde_json::Value::Null] {
        manifest["threads"][0]["comments"][0]["source_parent_id"] = value;
        write_manifest(&manifest);
        let error = library_bundle::import(&target, &archive).unwrap_err();
        assert!(
            error.to_string().contains("unknown field `source_parent_id`"),
            "{error}"
        );
        assert!(!target.exists());
    }
}

fn write_archive(archive: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(fs::File::create(archive).unwrap());
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

fn bad_archive(entries: &[(&str, &[u8])]) {
    let temp = Temp::new();
    let archive = temp.0.join("bad.zip");
    write_archive(&archive, entries);
    let target = temp.0.join("target");
    assert!(library_bundle::import(&target, &archive).is_err());
    assert!(!target.join("cache.sqlite").exists());
    assert!(!temp.0.join("escape").exists());
}
#[test]
fn rejects_traversal_and_wrong_version_without_database_mutation() {
    bad_archive(&[("../escape", b"escape")]);
    bad_archive(&[(
        "manifest.json",
        br#"{"schema":2,"groups":[],"items":[],"threads":[],"media":{}}"#,
    )]);
    bad_archive(&[("manifest.json",br#"{"schema":1,"groups":[],"items":[],"threads":[],"media":{"t3_missing":["complete.json","file.jpg"]}}"#)]);
}
#[test]
fn rejects_unlisted_files() {
    bad_archive(&[
        (
            "manifest.json",
            br#"{"schema":1,"groups":[],"items":[],"threads":[],"media":{}}"#,
        ),
        ("secrets.txt", b"not in manifest"),
    ]);
}
#[test]
fn duplicate_zip_names_are_rejected_before_database_creation() {
    let temp = Temp::new();
    let path = temp.0.join("duplicate.zip");
    let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
    for name in ["manifest.json", "manifesu.json"] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(br#"{"schema":1,"groups":[],"items":[],"threads":[],"media":{}}"#)
            .unwrap();
    }
    zip.finish().unwrap();
    let mut bytes = fs::read(&path).unwrap();
    let from = b"manifesu.json";
    for i in 0..=bytes.len() - from.len() {
        if &bytes[i..i + from.len()] == from {
            bytes[i..i + from.len()].copy_from_slice(b"manifest.json");
        }
    }
    fs::write(&path, bytes).unwrap();
    let target = temp.0.join("target");
    assert!(library_bundle::import(&target, &path).is_err());
    assert!(!target.exists());
}
#[cfg(unix)]
#[test]
fn export_rejects_media_symlinks() {
    let temp = Temp::new();
    let mut cache = Cache::open(temp.0.join("cache.sqlite")).unwrap();
    let mut t = fixture();
    t.link_url = None;
    t.media_urls = vec!["https://i.redd.it/synthetic.jpg".into()];
    cache.import(&t, 1024 * 1024).unwrap();
    cache.save_item(&t.id, "image", "Library", true).unwrap();
    let dir = temp.0.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(temp.0.join("private"), b"must not export").unwrap();
    std::os::unix::fs::symlink(temp.0.join("private"), dir.join("image.jpg")).unwrap();
    fs::write(
        dir.join("complete.json"),
        serde_json::to_vec(&serde_json::json!({"sources":t.media_urls,"files":["image.jpg"]}))
            .unwrap(),
    )
    .unwrap();
    assert!(library_bundle::export(&temp.0, &temp.0.join("library.zip")).is_err());
}
#[test]
fn invalid_completed_manifest_does_not_create_database_or_media() {
    let temp = Temp::new();
    let mut t = fixture();
    t.link_url = None;
    t.media_urls = vec!["https://i.redd.it/synthetic.jpg".into()];
    let manifest = serde_json::to_vec(&serde_json::json!({"schema":1,"groups":[],
        "items":[{"id":t.id,"kind":"image","collection":"Library","keep_forever":true,"saved_at":100}],
        "threads":[t],"media":{(t.id.clone()):["complete.json","image.jpg"]}})).unwrap();
    let archive = temp.0.join("invalid-media.zip");
    let mut zip = ZipWriter::new(fs::File::create(&archive).unwrap());
    for (name, bytes) in [
        ("manifest.json".to_owned(), manifest),
        (
            format!("media/{}/complete.json", t.id),
            br#"{"sources":["https://i.redd.it/synthetic.jpg"],"files":["unlisted.jpg"]}"#.to_vec(),
        ),
        (format!("media/{}/image.jpg", t.id), b"image".to_vec()),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();
    let target = temp.0.join("target");
    assert!(library_bundle::import(&target, &archive).is_err());
    assert!(!target.join("cache.sqlite").exists());
    assert!(!target.join("media").exists());
}
#[test]
fn explicit_linked_image_from_arbitrary_host_roundtrips() {
    let temp = Temp::new();
    let root = temp.0.join("source");
    fs::create_dir(&root).unwrap();
    let mut cache = Cache::open(root.join("cache.sqlite")).unwrap();
    let mut t = fixture();
    t.id = "t3_savedabcdef".into();
    t.comments.clear();
    t.missing.clear();
    t.source = Some("linked".into());
    t.media_urls.clear();
    t.link_url = Some("https://example.org/picture.png".into());
    cache.import(&t, 1024 * 1024).unwrap();
    cache.save_item(&t.id, "image", "Library", true).unwrap();
    let dir = root.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("linked.png"), b"explicitly saved image").unwrap();
    fs::write(
        dir.join("complete.json"),
        serde_json::to_vec(&serde_json::json!({"sources":[t.link_url],"files":["linked.png"]}))
            .unwrap(),
    )
    .unwrap();
    let archive = temp.0.join("linked.zip");
    library_bundle::export(&root, &archive).unwrap();
    let target = temp.0.join("restored");
    library_bundle::import(&target, &archive).unwrap();
    assert_eq!(
        fs::read(target.join("media").join(&t.id).join("linked.png")).unwrap(),
        b"explicitly saved image"
    );
}
fn assert_import_rejects_empty_last_asset(
    thread: &Thread,
    kind: &str,
    sources: &[String],
    assets: &[(&str, &[u8])],
) {
    let temp = Temp::new();
    let mut files: Vec<_> = assets.iter().map(|(name, _)| *name).collect();
    let marker = serde_json::to_vec(&serde_json::json!({"sources":sources,"files":files})).unwrap();
    files.push("complete.json");
    let manifest = serde_json::to_vec(&serde_json::json!({
        "schema": 1,
        "groups": [],
        "items": [{
            "id": thread.id, "kind": kind, "collection": "Library",
            "keep_forever": true, "saved_at": 100,
        }],
        "threads": [thread],
        "media": {(thread.id.clone()):files},
    }))
    .unwrap();
    let media = format!("media/{}", thread.id);
    let marker_name = format!("{media}/complete.json");
    let paths: Vec<_> = assets
        .iter()
        .map(|(name, _)| format!("{media}/{name}"))
        .collect();
    let mut entries = vec![
        ("manifest.json", manifest.as_slice()),
        (marker_name.as_str(), marker.as_slice()),
    ];
    entries.extend(paths.iter().zip(assets).map(|(p, (_, b))| (p.as_str(), *b)));

    // Leave all other entries intact, including the video in the poster case.
    let (empty_name, valid_bytes) = *assets.last().unwrap();
    entries.last_mut().unwrap().1 = b"";
    let archive = temp.0.join(format!("{kind}.zip"));
    write_archive(&archive, &entries);
    let target = temp.0.join(kind);
    fs::create_dir(&target).unwrap();
    let error = library_bundle::import(&target, &archive)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(&thread.id) && error.contains(empty_name) && error.contains("empty file"),
        "{error}"
    );
    assert!(!target.join("media").exists());
    assert!(!target.join("cache.sqlite").exists());
    assert_no_stage(&target);

    entries.last_mut().unwrap().1 = valid_bytes;
    write_archive(&archive, &entries);
    library_bundle::import(&target, &archive).unwrap();
    for (name, bytes) in assets {
        assert_eq!(fs::read(target.join(&media).join(name)).unwrap(), *bytes);
    }
    assert_eq!(fs::read(target.join(marker_name)).unwrap(), marker);
    assert_no_stage(&target);
}

#[test]
fn import_rejects_empty_linked_image_before_publication() {
    let mut linked = gallery("t3_linkedimage");
    linked.source = Some("linked".into());
    linked.media_urls.clear();
    let url = "https://example.invalid/picture.png".to_owned();
    linked.link_url = Some(url.clone());
    assert_import_rejects_empty_last_asset(&linked, "image", &[url], &[("linked.png", b"image")]);
}

#[test]
fn import_rejects_empty_poster_even_with_valid_video_before_publication() {
    let mut video = gallery("t3_video");
    video.media_urls = vec!["https://v.redd.it/example/DASHPlaylist.mpd".into()];
    assert_import_rejects_empty_last_asset(
        &video,
        "video",
        &video.media_urls,
        &[
            ("video.mp4", b"video bytes"),
            ("video.mp4.poster.jpg", b"poster bytes"),
        ],
    );
}

#[test]
fn importing_library_does_not_evict_existing_protected_content() {
    let temp = Temp::new();
    let source = temp.0.join("source");
    fs::create_dir(&source).unwrap();
    let mut imported = fixture();
    imported.id = "t3_imported".into();
    imported.comments.clear();
    imported.missing.clear();
    let mut cache = Cache::open(source.join("cache.sqlite")).unwrap();
    cache.import(&imported, 1024 * 1024).unwrap();
    cache
        .save_item(&imported.id, "post", "Library", true)
        .unwrap();
    let archive = temp.0.join("library.zip");
    library_bundle::export(&source, &archive).unwrap();
    let target = temp.0.join("target");
    fs::create_dir(&target).unwrap();
    let mut existing = Cache::open(target.join("cache.sqlite")).unwrap();
    let original = fixture();
    existing.import(&original, 1024 * 1024).unwrap();
    existing
        .save_item(&original.id, "post", "Original", true)
        .unwrap();
    library_bundle::import(&target, &archive).unwrap();
    assert_eq!(existing.read(&original.id).unwrap().unwrap(), original);
    assert!(existing.is_protected(&original.id).unwrap());
    assert!(existing.is_protected(&imported.id).unwrap());
}
#[test]
fn linked_article_without_images_roundtrips() {
    let temp = Temp::new();
    let root = temp.0.join("source");
    fs::create_dir(&root).unwrap();
    let mut cache = Cache::open(root.join("cache.sqlite")).unwrap();
    let mut t = fixture();
    t.id = "t3_savedarticle".into();
    t.comments.clear();
    t.missing.clear();
    t.source = Some("linked".into());
    t.media_urls.clear();
    t.link_url = Some("https://example.org/article".into());
    t.body = "Saved readable article text".into();
    cache.import(&t, 1024 * 1024).unwrap();
    cache.save_item(&t.id, "article", "Library", true).unwrap();
    let dir = root.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("complete.json");
    let archive = temp.0.join("article.zip");
    fs::write(
        &marker,
        br#"{"sources":["https://example.org/other-article"],"files":[]}"#,
    )
    .unwrap();
    let error = library_bundle::export(&root, &archive)
        .unwrap_err()
        .to_string();
    assert!(error.contains("completed media does not match"), "{error}");
    assert!(!archive.exists());

    fs::write(
        &marker,
        serde_json::to_vec(&serde_json::json!({"sources":[t.link_url],"files":[]})).unwrap(),
    )
    .unwrap();
    fs::write(dir.join("unlisted.jpg"), b"not a completed article image").unwrap();
    library_bundle::export(&root, &archive).unwrap();
    let target = temp.0.join("restored");
    library_bundle::import(&target, &archive).unwrap();
    let restored = Cache::open(target.join("cache.sqlite"))
        .unwrap()
        .read(&t.id)
        .unwrap()
        .unwrap();
    assert_eq!(restored, t);
    let restored_dir = target.join("media").join(&t.id);
    assert!(restored_dir.join("complete.json").is_file());
    assert!(!restored_dir.join("unlisted.jpg").exists());
}
#[test]
fn text_only_marker_and_image_roundtrip() {
    let temp = Temp::new();
    let root = temp.0.join("source");
    fs::create_dir(&root).unwrap();
    let mut cache = Cache::open(root.join("cache.sqlite")).unwrap();
    let mut text = fixture();
    text.id = "t3_textonly".into();
    text.comments.clear();
    text.missing.clear();
    text.media_urls.clear();
    text.link_url = Some("https://example.org/text".into());
    text.thumbnail_url = Some("https://i.redd.it/thumbnail.jpg".into());
    text.source = None;
    let mut image = fixture();
    image.id = "t3_image".into();
    image.comments.clear();
    image.missing.clear();
    image.media_urls = vec!["https://i.redd.it/synthetic.jpg".into()];
    image.link_url = None;
    image.source = Some("proxy".into());
    for thread in [&text, &image] {
        cache.import(thread, 1024 * 1024).unwrap();
        cache.save_item(&thread.id, "post", "Library", true).unwrap();
    }
    let text_dir = root.join("media").join(&text.id);
    fs::create_dir_all(&text_dir).unwrap();
    fs::write(text_dir.join("complete.json"), br#"{"sources":[],"files":[]}"#).unwrap();
    let image_dir = root.join("media").join(&image.id);
    fs::create_dir_all(&image_dir).unwrap();
    fs::write(image_dir.join("image.jpg"), b"image bytes").unwrap();
    fs::write(image_dir.join("complete.json"), serde_json::to_vec(&serde_json::json!({"sources":image.media_urls,"files":["image.jpg"]})).unwrap()).unwrap();
    let archive = temp.0.join("mixed.zip");
    library_bundle::export(&root, &archive).unwrap();
    let target = temp.0.join("restored");
    library_bundle::import(&target, &archive).unwrap();
    assert!(target.join("media").join(&text.id).join("complete.json").is_file());
    assert_eq!(fs::read(target.join("media").join(&image.id).join("image.jpg")).unwrap(), b"image bytes");
}
#[test]
fn image_thread_rejects_empty_completion_on_export_and_import() {
    let temp = Temp::new();
    let root = temp.0.join("source");
    fs::create_dir(&root).unwrap();
    let mut cache = Cache::open(root.join("cache.sqlite")).unwrap();
    let mut t = fixture();
    t.id = "t3_emptyimage".into();
    t.comments.clear();
    t.missing.clear();
    t.media_urls = vec!["https://i.redd.it/synthetic.jpg".into()];
    t.link_url = None;
    t.source = Some("proxy".into());
    cache.import(&t, 1024 * 1024).unwrap();
    cache.save_item(&t.id, "image", "Library", true).unwrap();
    let dir = root.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("complete.json"), br#"{"sources":[],"files":[]}"#).unwrap();
    assert!(library_bundle::export(&root, &temp.0.join("no-export.zip")).is_err());
    let manifest = serde_json::to_vec(&serde_json::json!({"schema":1,"groups":[],
        "items":[{"id":t.id,"kind":"image","collection":"Library","keep_forever":true,"saved_at":100}],
        "threads":[t],"media":{(t.id.clone()):["complete.json"]}})).unwrap();
    let archive = temp.0.join("invalid-empty.zip");
    let mut zip = ZipWriter::new(fs::File::create(&archive).unwrap());
    for (name, bytes) in [("manifest.json".to_owned(), manifest), (format!("media/{}/complete.json", t.id), br#"{"sources":[],"files":[]}"#.to_vec())] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();
    let target = temp.0.join("target");
    assert!(library_bundle::import(&target, &archive).is_err());
    assert!(!target.join("cache.sqlite").exists());
    assert!(!target.join("media").exists());
}
#[test]
fn filtered_media_url_rejects_empty_completion_on_export_and_import() {
    let temp = Temp::new();
    let root = temp.0.join("source");
    fs::create_dir(&root).unwrap();
    let mut cache = Cache::open(root.join("cache.sqlite")).unwrap();
    let mut t = fixture();
    t.id = "t3_filteredmedia".into();
    t.comments.clear();
    t.missing.clear();
    t.media_urls = vec!["not a valid media URL".into()];
    t.link_url = None;
    t.source = Some("proxy".into());
    cache.import(&t, 1024 * 1024).unwrap();
    cache.save_item(&t.id, "image", "Library", true).unwrap();
    let dir = root.join("media").join(&t.id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("complete.json"), br#"{"sources":[],"files":[]}"#).unwrap();
    assert!(library_bundle::export(&root, &temp.0.join("no-export.zip")).is_err());
    let manifest = serde_json::to_vec(&serde_json::json!({"schema":1,"groups":[],
        "items":[{"id":t.id,"kind":"image","collection":"Library","keep_forever":true,"saved_at":100}],
        "threads":[t],"media":{(t.id.clone()):["complete.json"]}})).unwrap();
    let archive = temp.0.join("invalid-filtered-empty.zip");
    let mut zip = ZipWriter::new(fs::File::create(&archive).unwrap());
    for (name, bytes) in [("manifest.json".to_owned(), manifest), (format!("media/{}/complete.json", t.id), br#"{"sources":[],"files":[]}"#.to_vec())] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();
    let target = temp.0.join("target-filtered");
    assert!(library_bundle::import(&target, &archive).is_err());
    assert!(!target.join("cache.sqlite").exists());
    assert!(!target.join("media").exists());
}
#[test]
fn export_never_overwrites_existing_files_or_managed_application_paths() {
    let temp = Temp::new();
    let root = temp.0.join("data");
    fs::create_dir(&root).unwrap();
    let mut cache = Cache::open(root.join("cache.sqlite")).unwrap();
    cache.import(&fixture(), 1024 * 1024).unwrap();
    let before = fs::read(root.join("cache.sqlite")).unwrap();
    assert!(library_bundle::export(&root, &root.join("cache.sqlite")).is_err());
    assert_eq!(fs::read(root.join("cache.sqlite")).unwrap(), before);
    let existing = temp.0.join("backup.zip");
    fs::write(&existing, b"existing backup must survive").unwrap();
    assert!(library_bundle::export(&root, &existing).is_err());
    assert_eq!(fs::read(existing).unwrap(), b"existing backup must survive");
    for path in [
        "media/new.zip",
        "ca/new.zip",
        "browser/new.zip",
        "logs/new.zip",
        "cache.sqlite-wal",
    ] {
        let output = root.join(path);
        assert!(library_bundle::export(&root, &output).is_err());
        assert!(!output.exists());
    }
    library_bundle::export(&root, &root.join("linked-content.zip")).unwrap();
    assert!(root.join("linked-content.zip").is_file());
    assert!(library_bundle::export(&root, &root.join("media/../cache.sqlite")).is_err());
    assert_eq!(fs::read(root.join("cache.sqlite")).unwrap(), before);
}

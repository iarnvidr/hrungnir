use reddit_offline::{library_bundle, Cache, Comment, Thread};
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
        Self(p)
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
    fs::write(
        dir.join("complete.json"),
        serde_json::to_vec(&serde_json::json!({"sources":[t.link_url],"files":[]})).unwrap(),
    )
    .unwrap();
    let archive = temp.0.join("article.zip");
    library_bundle::export(&root, &archive).unwrap();
    let target = temp.0.join("restored");
    library_bundle::import(&target, &archive).unwrap();
    let restored = Cache::open(target.join("cache.sqlite"))
        .unwrap()
        .read(&t.id)
        .unwrap()
        .unwrap();
    assert_eq!(restored, t);
    assert!(target
        .join("media")
        .join(&t.id)
        .join("complete.json")
        .is_file());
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
    text.link_url = None;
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

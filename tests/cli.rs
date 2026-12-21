use std::process::{Command, Output};

fn run(db: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_reddit-offline"))
        .arg(db)
        .args(args)
        .output()
        .unwrap()
}

fn cli_media(root: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_reddit-offline"))
        .args(["--cli", "--data-dir"])
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

fn media_json(output: Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn cli_media_status_is_read_only_inventory() {
    let parent = std::env::temp_dir().join(format!("reddit-cli-media-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&parent);
    let root = parent.join("data");
    let status = &["media", "status"];
    assert_eq!(
        media_json(cli_media(&root, status)),
        serde_json::json!({
            "status": "missing", "file_count": 0, "logical_bytes": 0,
        })
    );
    assert!(!root.exists());
    for args in [&["media"][..], &["media", "invalid"], &["media", "status", "extra"],
        &["media", "fetch"], &["media", "fetch", "../bad"], &["media", "fetch", "t3_missing"]] {
        assert!(!cli_media(&root, args).status.success());
        assert!(!root.exists());
    }

    for args in [
        &["--running", "media", "status"][..],
        &["--data-dir", "unused", "media", "status"],
        &["--unknown", "media", "status"],
    ] {
        assert!(!cli_media(&root, args).status.success());
        assert!(!root.exists());
    }
    let working = parent.join("working");
    std::fs::create_dir_all(&working).unwrap();
    for value in ["--running", "", "media"] {
        let output = Command::new(env!("CARGO_BIN_EXE_reddit-offline"))
            .args(["--cli", "--data-dir", value])
            .args(if value == "media" { &["status"][..] } else { &["media", "status"][..] })
            .env("HRUNGNIR_DATA_DIR", &root)
            .current_dir(&working)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!root.exists());
        assert!(std::fs::read_dir(&working).unwrap().next().is_none());
    }

    let media = root.join("media");
    std::fs::create_dir_all(&media).unwrap();
    assert_eq!(
        media_json(cli_media(&root, status)),
        serde_json::json!({
            "status": "inventory", "file_count": 0, "logical_bytes": 0,
        })
    );
    let post = media.join("t3_fixture");
    std::fs::create_dir_all(post.join("nested")).unwrap();
    std::fs::write(post.join("asset.bin"), b"abc").unwrap();
    std::fs::write(post.join("partial.tmp"), b"12345").unwrap();
    std::fs::write(post.join("complete.json"), b"marker").unwrap();
    std::fs::write(post.join("nested/ignored"), b"nested").unwrap();
    std::fs::create_dir_all(media.join("invalid")).unwrap();
    std::fs::write(media.join("invalid/ignored"), b"invalid").unwrap();
    std::fs::create_dir_all(media.join("t3_")).unwrap();
    std::fs::write(media.join("t3_/ignored"), b"no suffix").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = parent.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("asset.bin"), b"outside").unwrap();
        symlink(outside.join("asset.bin"), post.join("link")).unwrap();
        symlink(&outside, media.join("t3_linked")).unwrap();
    }
    let sorted_entries = |path: &std::path::Path| {
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        entries
    };
    let before = (sorted_entries(&media), sorted_entries(&post));
    let fixture_files = [
        post.join("asset.bin"),
        post.join("partial.tmp"),
        post.join("complete.json"),
        post.join("nested/ignored"),
        media.join("invalid/ignored"),
        media.join("t3_/ignored"),
    ];
    let contents = || {
        fixture_files
            .iter()
            .map(|path| std::fs::read(path).unwrap())
            .collect::<Vec<_>>()
    };
    let before_contents = contents();
    assert_eq!(
        media_json(cli_media(&root, status)),
        serde_json::json!({
            "status": "inventory", "file_count": 2, "logical_bytes": 8,
        })
    );
    assert_eq!((sorted_entries(&media), sorted_entries(&post)), before);
    assert_eq!(contents(), before_contents);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn cli_media_status_can_inspect_one_id() {
    let root = std::env::temp_dir().join(format!("reddit-cli-media-selected-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let selected = &["media", "status", "t3_selected"];
    let missing = serde_json::json!({
        "status": "missing", "post_id": "t3_selected", "file_count": 0, "logical_bytes": 0,
    });
    for id in ["t3_", "../t3_selected", "t3_selected/../other", "t3_selected\\other"] {
        assert!(!cli_media(&root, &["media", "status", id]).status.success());
    }
    assert!(!cli_media(&root, &["media", "status", "t3_one", "t3_two"])
        .status
        .success());
    let max_id = format!("t3_{}", "a".repeat(125));
    let too_long_id = format!("t3_{}", "a".repeat(126));
    assert_eq!(max_id.len(), 128);
    assert_eq!(too_long_id.len(), 129);
    let report = media_json(cli_media(&root, &["media", "status", &max_id]));
    assert_eq!(report["post_id"].as_str(), Some(max_id.as_str()));
    assert!(!cli_media(&root, &["media", "status", &too_long_id])
        .status
        .success());
    assert_eq!(media_json(cli_media(&root, selected)), missing);
    assert!(!root.exists());

    let other = root.join("media/t3_other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("asset.bin"), b"not selected").unwrap();
    assert_eq!(media_json(cli_media(&root, selected)), missing);
    let post = root.join("media/t3_selected");
    std::fs::write(&post, b"not a directory").unwrap();
    assert!(!cli_media(&root, selected).status.success());
    std::fs::remove_file(&post).unwrap();
    std::fs::create_dir(&post).unwrap();
    assert_eq!(
        media_json(cli_media(&root, selected)),
        serde_json::json!({
            "status": "inventory", "post_id": "t3_selected", "file_count": 0, "logical_bytes": 0,
        })
    );
    std::fs::write(post.join("partial.tmp"), b"partial").unwrap();
    std::fs::write(post.join("complete.json"), b"marker").unwrap();
    assert_eq!(
        media_json(cli_media(&root, selected)),
        serde_json::json!({
            "status": "inventory", "post_id": "t3_selected", "file_count": 1, "logical_bytes": 7,
        })
    );
    assert!(!root.join("cache.sqlite").exists());
    assert_eq!(std::fs::read(post.join("partial.tmp")).unwrap(), b"partial");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&post, root.join("media/t3_link")).unwrap();
        assert!(!cli_media(&root, &["media", "status", "t3_link"]).status.success());
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn standalone_cli_accepts_single_dash_data_dir() {
    let root = std::env::temp_dir().join(format!("reddit-cli-single-dash-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_reddit-offline"))
        .args(["--cli", "--data-dir", "-scratch", "doctor"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(root.join("-scratch/cache.sqlite").is_file());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn cli_media_status_rejects_symlinked_media_root() {
    let parent = std::env::temp_dir().join(format!("reddit-cli-media-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&parent);
    let root = parent.join("data");
    let target = parent.join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    std::os::unix::fs::symlink(&target, root.join("media")).unwrap();
    assert!(!cli_media(&root, &["media", "status"]).status.success());
    assert!(!cli_media(&root, &["media", "status", "t3_selected"]).status.success());
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn cli_import_restore_prune_and_cache_miss() {
    let db = std::env::temp_dir().join(format!("reddit-offline-cli-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&db);
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/thread.json");
    assert!(run(&db, &["import", fixture, "10000"]).status.success());
    let listed: Vec<String> = serde_json::from_slice(&run(&db, &["list"]).stdout).unwrap();
    assert_eq!(listed, vec!["t3_fixture"]);
    let thread: reddit_offline::Thread =
        serde_json::from_slice(&run(&db, &["read", "t3_fixture"]).stdout).unwrap();
    assert_eq!(thread.id, "t3_fixture");
    assert!(!thread.missing.is_empty());
    assert!(run(&db, &["position", "t3_fixture", "t1_reply"])
        .status
        .success());
    let restored: (String, String) =
        serde_json::from_slice(&run(&db, &["restore"]).stdout).unwrap();
    assert_eq!(restored.1, "t1_reply");
    let doctor: serde_json::Value = serde_json::from_slice(&run(&db, &["doctor"]).stdout).unwrap();
    assert_eq!(doctor["integrity"], "ok");
    assert!(run(&db, &["prune", "9223372036854775807"]).status.success());
    let miss = run(&db, &["read", "t3_fixture"]);
    assert!(!miss.status.success());
    assert!(String::from_utf8(miss.stderr)
        .unwrap()
        .contains("network fallback disabled"));
    std::fs::remove_file(db).unwrap();
}

//! Explicit web browsing is isolated from the local reader and Reddit worker.
use reddit_offline::{
    desktop::{DesktopStore, Snapshot},
    diagnostics::event,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    future::Future,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use tauri::{Manager, State, WebviewUrl, WebviewWindowBuilder};

pub struct LinkStore {
    pub root: PathBuf,
    pub server: reddit_offline::media_server::MediaServer,
    article_gate: tokio::sync::Mutex<()>,
}
impl LinkStore {
    pub async fn new(root: PathBuf) -> Result<Self, String> {
        let server = reddit_offline::media_server::MediaServer::start(root.join("previews"))
            .await
            .map_err(|e| e.to_string())?;
        Ok(Self {
            root,
            server,
            article_gate: tokio::sync::Mutex::new(()),
        })
    }
    pub fn enrich(&self, snapshot: &mut Snapshot) {
        snapshot.link_previews =
            reddit_offline::link_preview::entries(&self.root, &self.server.base, &snapshot.threads);
    }
}

#[tauri::command]
pub async fn fetch_link_previews(
    store: State<'_, DesktopStore>,
    links: State<'_, LinkStore>,
    ids: Vec<String>,
) -> Result<BTreeMap<String, reddit_offline::link_preview::LinkPreview>, String> {
    if ids.len() > 100 {
        return Err("Too many listing previews".into());
    }
    let cache = reddit_offline::Cache::open(store.path()).map_err(|e| e.to_string())?;
    let mut threads = Vec::new();
    for id in ids {
        if let Some(mut thread) = cache.read(&id).map_err(|e| e.to_string())? {
            thread.body.clear();
            thread.comments.clear();
            thread.missing.clear();
            threads.push(thread);
        }
    }
    drop(cache);
    let started = std::time::Instant::now();
    // Each image already has a bounded request timeout. A batch-wide deadline
    // used to cancel later thumbnails before their requests could finish.
    let result = reddit_offline::link_preview::download(&links.root, &threads).await;
    event(
        "listing.previews",
        serde_json::json!({"posts":threads.len(),"elapsed_ms":started.elapsed().as_millis(),"complete":result.is_ok()}),
    );
    Ok(reddit_offline::link_preview::entries(
        &links.root,
        &links.server.base,
        &threads,
    ))
}

#[derive(Serialize, Deserialize)]
struct ArticleCache {
    source: String,
    captured_at: i64,
    title: String,
    body: String,
    url: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ArticleResult {
    Loaded {
        source: String,
        title: String,
        body: String,
        url: String,
        cached: bool,
    },
    CacheMiss,
}

impl ArticleCache {
    fn loaded(self, cached: bool) -> ArticleResult {
        ArticleResult::Loaded {
            source: self.source,
            title: self.title,
            body: self.body,
            url: self.url,
            cached,
        }
    }
}

fn external_article_source(source: &str) -> Result<(), String> {
    let url = reddit_offline::linked_content::public_url(source)?;
    if url
        .host_str()
        .is_some_and(|host| host == "reddit.com" || host.ends_with(".reddit.com"))
    {
        return Err("Open this Reddit post through its comments instead".into());
    }
    Ok(())
}

fn read_article_cache(path: &Path, source: &str, now: i64, hours: Option<u32>) -> Option<ArticleCache> {
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    reddit_offline::library_bundle::no_symlinks(path).ok()?;
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let saved: ArticleCache = serde_json::from_slice(&bytes).ok()?;
    (saved.source == source
        && saved.captured_at > 0
        && saved.captured_at <= now
        && hours.is_none_or(|hours| now - saved.captured_at < i64::from(hours) * 3600)
        && !saved.body.trim().is_empty()
        && reddit_offline::linked_content::public_url(&saved.url).is_ok())
    .then_some(saved)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn fetch_link_article(
    store: State<'_, DesktopStore>,
    links: State<'_, LinkStore>,
    id: String,
    cached_only: bool,
    expected_source: String,
) -> Result<ArticleResult, String> {
    article_operation(
        store.inner(),
        &links.root,
        &links.article_gate,
        id,
        cached_only,
        expected_source,
        |source| async move { reddit_offline::linked_content::read_article(&source).await },
    )
    .await
}

async fn article_operation<F>(
    store: &DesktopStore,
    root: &Path,
    article_gate: &tokio::sync::Mutex<()>,
    id: String,
    cached_only: bool,
    expected_source: String,
    fetch: impl FnOnce(String) -> F,
) -> Result<ArticleResult, String>
where
    F: Future<Output = Result<reddit_offline::linked_content::Article, String>>,
{
    if !id.starts_with("t3_")
        || !(4..=128).contains(&id.len())
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("Invalid post identity".into());
    }
    let directory = root.join("articles");
    let path = directory.join(format!("{id}.json"));
    if cached_only {
        if external_article_source(&expected_source).is_err() {
            return Ok(ArticleResult::CacheMiss);
        }
        let store = store.clone();
        let deadline = Instant::now() + Duration::from_secs(2);
        return tauri::async_runtime::spawn_blocking(move || {
            let policy = store
                .retained_article_policy(&id, &expected_source, deadline)
                .map_err(|error| error.to_string())?;
            Ok(policy
                .and_then(|(now, hours)| read_article_cache(&path, &expected_source, now, hours))
                .map_or(ArticleResult::CacheMiss, |saved| saved.loaded(true)))
        })
        .await
        .map_err(|error| error.to_string())?;
    }

    let _gate = article_gate.lock().await;
    let thread = store
        .read(&id)
        .map_err(|e| e.to_string())?
        .ok_or("Post is no longer cached")?;
    let source = thread
        .link_url
        .ok_or("This post has no external article link")?;
    if thread.id != id || source != expected_source {
        return Err("The linked article changed; reopen the post to read it".into());
    }
    external_article_source(&source)?;
    let cache = reddit_offline::Cache::open(store.path()).map_err(|e| e.to_string())?;
    let policy = if cache.is_protected(&id).map_err(|e| e.to_string())? {
        None
    } else {
        cache
            .groups()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|group| {
                group
                    .subreddits
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&thread.subreddit))
            })
            .map(|group| group.post_cache_hours)
            .unwrap_or(Some(cache.post_cache_hours().map_err(|e| e.to_string())?))
    };
    drop(cache);
    reddit_offline::library_bundle::no_symlinks(&path).map_err(|e| e.to_string())?;
    let now = (reddit_offline::diagnostics::now_ms() / 1000) as i64;
    if let Some(saved) = read_article_cache(&path, &source, now, policy) {
        return Ok(saved.loaded(true));
    }
    let started = Instant::now();
    let article = fetch(source.clone()).await?;
    let saved = ArticleCache {
        source,
        captured_at: now,
        title: article.title,
        body: article.body,
        url: article.source_url,
    };
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    // A small independent text cache. Normal eviction never touches saved Library content.
    let mut files: Vec<_> = std::fs::read_dir(&directory)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .collect();
    files.sort_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok());
    let mut used: u64 = files
        .iter()
        .filter(|entry| entry.path() != path)
        .filter_map(|entry| entry.metadata().ok())
        .map(|m| m.len())
        .sum();
    let bytes = serde_json::to_vec(&saved).map_err(|e| e.to_string())?;
    for file in files {
        if file.path() == path {
            continue;
        }
        if used + bytes.len() as u64 <= 32 * 1024 * 1024 {
            break;
        }
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        if std::fs::remove_file(file.path()).is_ok() {
            used = used.saturating_sub(size);
        }
    }
    let temporary = directory.join(format!("{id}.part"));
    reddit_offline::library_bundle::no_symlinks(&temporary).map_err(|e| e.to_string())?;
    if let Err(error) =
        std::fs::write(&temporary, bytes).and_then(|_| std::fs::rename(&temporary, &path))
    {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    event(
        "article.read",
        serde_json::json!({"thread_id":id,"elapsed_ms":started.elapsed().as_millis(),"body_bytes":saved.body.len()}),
    );
    Ok(saved.loaded(false))
}

static WINDOW_ID: AtomicU64 = AtomicU64::new(1);

// The reader supplies a preference, never an executable or a custom scheme.
fn handoff_url(input: &str, destination: &str) -> Result<tauri::Url, String> {
    let mut target = reddit_offline::linked_content::public_url(input)?;
    let original = tauri::Url::parse(input).map_err(|e| e.to_string())?;
    target.set_fragment(original.fragment());
    match destination {
        "browser" => Ok(target),
        "muninn" => {
            if !matches!(
                target.host_str(),
                Some("www.youtube.com" | "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtu.be")
            ) {
                return Err("Muninn accepts YouTube links only".into());
            }
            let mut link = tauri::Url::parse("muninn://open").map_err(|e| e.to_string())?;
            link.query_pairs_mut().append_pair("url", target.as_str());
            Ok(link)
        }
        _ => Err("Unknown link destination".into()),
    }
}

#[tauri::command]
pub async fn open_web_link(
    app: tauri::AppHandle,
    url: String,
    destination: Option<String>,
) -> Result<String, String> {
    let destination = destination.as_deref().unwrap_or("reader");
    if destination == "reader" {
        return open_window(app, url, None).await;
    }
    let link = handoff_url(&url, destination)?;
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    let status = tauri::async_runtime::spawn_blocking(move || {
        std::process::Command::new(opener).arg(link.as_str()).status()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("Could not open {destination}. Check the app is installed."));
    }
    Ok(destination.into())
}

#[tauri::command]
pub async fn interactive_search(
    app: tauri::AppHandle,
    query: String,
    subreddit: Option<String>,
) -> Result<String, String> {
    let url = reddit_offline::web_search::search_url(&query, subreddit.as_deref(), true)?;
    let scope = subreddit.map(|s| {
        let name = s.trim().trim_matches('/');
        name.strip_prefix("r/").unwrap_or(name).to_owned()
    });
    open_window(app, url.into(), Some(DiscussionSearch { scope })).await
}

struct DiscussionSearch {
    scope: Option<String>,
}

#[tauri::command]
pub fn show_search_results(app: tauri::AppHandle, label: String) -> Result<(), String> {
    let window = label.strip_prefix("discussion-search-")
        .and_then(|n| n.parse::<u64>().ok())
        .and_then(|_| app.get_webview_window(&label))
        .ok_or("The DuckDuckGo results window has closed.")?;
    window.unminimize().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

// Only an explicit interactive search can hand off discussions to the reader.
// Normal external article windows keep their original navigation behavior.
fn route_result(app: &tauri::AppHandle, url: &tauri::Url, search: Option<&DiscussionSearch>) -> bool {
    let Some(scope) = search else { return false };
    let Some(link) = reddit_offline::web_search::discussion(url.as_str(), scope.scope.as_deref()) else {
        return false;
    };
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        super::open_app_links(&handle, [link.url]);
    });
    true
}

async fn open_window(app: tauri::AppHandle, url: String, search: Option<DiscussionSearch>) -> Result<String, String> {
    let mut target = reddit_offline::linked_content::public_url(&url)?;
    if let Ok(original) = tauri::Url::parse(&url) {
        target.set_fragment(original.fragment());
    }
    let prefix = if search.is_some() { "discussion-search" } else { "web-link" };
    let label = format!("{prefix}-{}", WINDOW_ID.fetch_add(1, Ordering::Relaxed));
    let search = search.map(std::sync::Arc::new);
    let result = label.clone();
    let handle = app.clone();
    super::on_main(app, move || {
        let popup_app = handle.clone();
        let nav_app = handle.clone();
        let nav_search = search.clone();
        let popup_label = label.clone();
        WebviewWindowBuilder::new(&handle, &label, WebviewUrl::External(target.clone()))
            .title(format!(
                "{} — Web · Hrungnir",
                target.host_str().unwrap_or("Web")
            ))
            .inner_size(1100.0, 780.0)
            .min_inner_size(480.0, 360.0)
            .incognito(true)
            .on_navigation(move |url| {
                !route_result(&nav_app, url, nav_search.as_deref())
                    && reddit_offline::linked_content::public_url(url.as_str()).is_ok()
            })
            .on_document_title_changed(|window, _| {
                if let Ok(url) = window.url() {
                    let _ = window.set_title(&format!(
                        "{} — Web · Hrungnir",
                        url.host_str().unwrap_or("Web")
                    ));
                }
            })
            .on_new_window(move |url, _| {
                if !route_result(&popup_app, &url, search.as_deref())
                    && reddit_offline::linked_content::public_url(url.as_str()).is_ok() {
                    let app = popup_app.clone();
                    let label = popup_label.clone();
                    tauri::async_runtime::spawn(async move {
                        let handle = app.clone();
                        let _ = super::on_main(app, move || {
                            if let Some(window) = handle.get_webview_window(&label) {
                                window.navigate(url).map_err(|e| e.to_string())?;
                            }
                            Ok(())
                        })
                        .await;
                    });
                }
                tauri::webview::NewWindowResponse::Deny
            })
            .build()
            .map_err(|e| e.to_string())?;
        Ok(())
    })
    .await?;
    event(
        "web_link.open",
        serde_json::json!({"window":result,"persistent_profile":false}),
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reddit_offline::{desktop::PAYLOAD_BUDGET, Cache, Thread};
    use rusqlite::Connection;
    use std::{fs, future, sync::atomic::AtomicUsize};

    const ID: &str = "t3_article";
    #[test]
    fn external_links_preserve_the_target_and_only_route_youtube_to_muninn() {
        let url = "https://www.youtube.com/watch?v=abc&list=xyz&t=90#detail";
        assert_eq!(handoff_url(url, "browser").unwrap().as_str(), url);
        let link = handoff_url(url, "muninn").unwrap();
        assert_eq!(link.scheme(), "muninn");
        assert_eq!(link.host_str(), Some("open"));
        assert_eq!(link.query_pairs().count(), 1);
        assert_eq!(link.query_pairs().next().unwrap().1, url);
        assert!(handoff_url("https://youtu.be/abc", "muninn").is_ok());
        assert!(handoff_url("https://youtube.com.example.org", "muninn").is_err());
        assert!(handoff_url("https://user@youtube.com", "muninn").is_err());
        assert!(handoff_url("file:///tmp/foo", "browser").is_err());
        assert!(handoff_url("https://localhost/", "browser").is_err());
        assert!(handoff_url(url, "custom").is_err());
    }
    const SOURCE: &str = "https://example.org/article";
    const BODY: &str =
        "Readable article text already on disk. It should not depend on the publisher being reachable.";

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let mut nonce = [0; 8];
            getrandom::fill(&mut nonce).unwrap();
            let root = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("hrungnir-article-{:016x}", u64::from_ne_bytes(nonce)));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn local_article_uses_valid_disk_text_without_waiting_or_writing() {
        tauri::async_runtime::block_on(async {
            let dir = TestDir::new();
            let root = &dir.0;
            let store = DesktopStore::new(root.join("cache.sqlite"));
            let now = (reddit_offline::diagnostics::now_ms() / 1000) as i64;
            let group = |id: &str, hours| reddit_offline::organization::SubredditGroup {
                id: id.into(),
                name: id.into(),
                subreddits: vec![id.into()],
                post_cache_hours: hours,
                watched_media_hours: None,
            };
            let mut cache = Cache::open(store.path()).unwrap();
            cache.set_post_cache_hours(1).unwrap();
            cache.put_group(&group("longer", Some(10))).unwrap();
            cache.put_group(&group("forever", None)).unwrap();
            for (id, subreddit, age_hours, keep) in [
                (ID, "longer", 3, false),
                ("t3_expired", "test", 3, false),
                ("t3_fresh", "test", 0, false),
                ("t3_kept", "test", 100, true),
                ("t3_protected", "forever", 100, false),
                ("t3_absent_article", "test", 0, false),
            ] {
                let thread: Thread = serde_json::from_value(serde_json::json!({
                    "id": id, "subreddit": subreddit, "source": "proxy", "title": "Post title",
                    "body": "", "captured_at": now - age_hours * 3600,
                    "link_url": SOURCE, "comments": [], "missing": [],
                }))
                .unwrap();
                cache.import(&thread, PAYLOAD_BUDGET).unwrap();
                if keep {
                    cache.save_item(id, "post", "Tests", true).unwrap();
                }
            }
            drop(cache);
            let db = Connection::open(store.path()).unwrap();
            // Writable Cache::open would restore the trigger and remove the orphan;
        // A fresh article on an old discussion must still be readable.
            db.execute_batch(
                "DROP TRIGGER organization_delete;
                 INSERT INTO saved_items VALUES('t3_orphan','post','Tests',0,1);
                 INSERT INTO threads
                   SELECT 't3_wrong_payload',captured_at,bytes,payload FROM threads WHERE id='t3_article';
                 BEGIN IMMEDIATE;",
            )
            .unwrap();
            let before = fs::read(store.path()).unwrap();
            let gate = tokio::sync::Mutex::new(());
            let gate_guard = gate.lock().await;
            let publisher_calls = AtomicUsize::new(0);
            let lookup = |id: &str, source: &str| {
                tokio::time::timeout(
                    Duration::from_secs(3),
                    article_operation(
                        &store,
                        root,
                        &gate,
                        id.into(),
                        true,
                        source.into(),
                        |_| {
                            publisher_calls.fetch_add(1, Ordering::SeqCst);
                            future::ready(Err("unexpected publisher request".into()))
                        },
                    ),
                )
            };
            let article_dir = root.join("articles");
            let absent = lookup("t3_absent_article", SOURCE).await.unwrap().unwrap();
            assert!(matches!(absent, ArticleResult::CacheMiss));
            assert!(!article_dir.exists());
            fs::create_dir(&article_dir).unwrap();
            let write = |id: &str, source: &str, captured_at, body: &str| {
                let file = article_dir.join(format!("{id}.json"));
                let bytes = serde_json::to_vec(&ArticleCache {
                    source: source.into(),
                    captured_at,
                    title: "Article title".into(),
                    body: body.into(),
                    url: "https://example.net/final".into(),
                })
                .unwrap();
                fs::write(&file, &bytes).unwrap();
                (file, bytes)
            };
            for id in [ID, "t3_kept", "t3_protected"] {
                let (file, bytes) = write(id, SOURCE, now - 2 * 3600, BODY);
                let loaded = lookup(id, SOURCE)
                    .await
                    .expect("cache lookup waited for the live gate")
                    .unwrap();
                assert_eq!(
                    serde_json::to_value(loaded).unwrap(),
                    serde_json::json!({
                        "status": "loaded", "source": SOURCE, "title": "Article title", "body": BODY,
                        "url": "https://example.net/final", "cached": true,
                    }),
                );
                assert_eq!(fs::read(file).unwrap(), bytes);
            }
        write("t3_expired", SOURCE, now, BODY);
        assert!(matches!(lookup("t3_expired", SOURCE).await.unwrap().unwrap(), ArticleResult::Loaded { .. }));
        let stale = lookup(ID, "https://example.org/stale").await.unwrap().unwrap();
            assert!(matches!(stale, ArticleResult::CacheMiss));
            for (id, source, timestamp, body) in [
                ("t3_fresh", SOURCE, now - 2 * 3600, BODY), // post fresh, article expired
                ("t3_fresh", "https://example.org/changed", now, BODY),
                ("t3_fresh", SOURCE, now + 3600, BODY),
                ("t3_fresh", SOURCE, now, " \n "),
                ("t3_missing", SOURCE, now, BODY),
                ("t3_wrong_payload", SOURCE, now, BODY),
            ] {
                let (file, bytes) = write(id, source, timestamp, body);
                let miss = lookup(id, SOURCE)
                    .await
                    .expect("cache miss waited for the live gate")
                    .unwrap();
                assert_eq!(
                    serde_json::to_value(miss).unwrap(),
                    serde_json::json!({"status": "cache_miss"}),
                    "{id}",
                );
                assert_eq!(fs::read(file).unwrap(), bytes);
                assert!(!article_dir.join(format!("{id}.part")).exists());
            }
            assert_eq!(publisher_calls.load(Ordering::SeqCst), 0);
            assert_eq!(fs::read(store.path()).unwrap(), before);
            db.execute_batch("ROLLBACK; DROP TABLE app_settings;").unwrap();
            let broken = fs::read(store.path()).unwrap();
            let error = lookup(ID, SOURCE).await.unwrap().unwrap_err();
            assert!(error.contains("app_settings"), "{error}");
            assert_eq!(fs::read(store.path()).unwrap(), broken);
            assert_eq!(publisher_calls.load(Ordering::SeqCst), 0);
            drop(gate_guard);
        });
    }
}

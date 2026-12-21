//! Portable, bounded saved-library archives. Only explicitly listed media is copied.
//! Callers must serialize media writes: the app uses its media gate, and CLI
//! archive operations require the app closed and no other writer to the root.
use crate::{
    organization::{SavedItem, SubredditGroup},
    Cache, Comment, Result, Thread,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    error::Error,
    fs::{self, File},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const MAX_FILE: u64 = 128 * 1024 * 1024;
const MAX_TOTAL: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
const MAX_CACHED_MARKER: u64 = 65_536;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    groups: Vec<SubredditGroup>,
    items: Vec<SavedItem>,
    #[serde(deserialize_with = "schema_one_threads")]
    threads: Vec<Thread>,
    media: BTreeMap<String, Vec<String>>,
}

// Keep the schema-1 import shape separate from the live cache format.
#[derive(Deserialize)]
#[serde(remote = "Thread", deny_unknown_fields)]
struct SchemaOneThread {
    id: String,
    subreddit: String,
    title: String,
    body: String,
    captured_at: i64,
    #[serde(deserialize_with = "schema_one_comments")]
    comments: Vec<Comment>,
    missing: Vec<String>,
    #[serde(default)]
    permalink: Option<String>,
    #[serde(default)]
    link_url: Option<String>,
    #[serde(default)]
    thumbnail_url: Option<String>,
    #[serde(default)]
    flair: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    comments_status: Option<String>,
    #[serde(default)]
    comment_count: Option<u64>,
    #[serde(default)]
    media_urls: Vec<String>,
}

#[derive(Deserialize)]
#[serde(remote = "Comment", deny_unknown_fields)]
struct SchemaOneComment {
    id: String,
    parent_id: String,
    // Not a recognized input key, even when explicitly set to null.
    #[serde(skip)]
    source_parent_id: Option<String>,
    #[serde(skip)]
    score: Option<i32>,
    #[serde(skip)]
    created: Option<String>,
    #[serde(skip)]
    video_url: Option<String>,
    body: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    author_flair: Option<String>,
}

fn schema_one_threads<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<Thread>, D::Error> {
    #[derive(Deserialize)]
    struct Row(#[serde(with = "SchemaOneThread")] Thread);

    Ok(Vec::<Row>::deserialize(deserializer)?
        .into_iter()
        .map(|row| row.0)
        .collect())
}

fn schema_one_comments<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<Comment>, D::Error> {
    #[derive(Deserialize)]
    struct Row(#[serde(with = "SchemaOneComment")] Comment);

    Ok(Vec::<Row>::deserialize(deserializer)?
        .into_iter()
        .map(|row| row.0)
        .collect())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Complete {
    sources: Vec<String>,
    files: Vec<String>,
}
fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}
fn safe_id(s: &str) -> bool {
    s.starts_with("t3_") && s.len() > 3 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
pub fn no_symlinks(path: &Path) -> Result<()> {
    for ancestor in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        match fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err("library path contains a symlink".into())
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
fn media_error(path: &Path, error: impl std::fmt::Display) -> Box<dyn Error> {
    format!("Library media {}: {error}", path.display()).into()
}
fn existing_metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(media_error(path, e)),
    }
}
fn regular_size_if_present(path: &Path) -> Result<Option<u64>> {
    no_symlinks(path).map_err(|e| media_error(path, e))?;
    match existing_metadata(path)? {
        Some(meta) if meta.is_file() && meta.len() <= MAX_FILE => Ok(Some(meta.len())),
        Some(_) => Err(media_error(path, "not a regular file or exceeds size limit")),
        None => Ok(None),
    }
}
fn regular(path: &Path) -> Result<u64> {
    regular_size_if_present(path)?.ok_or_else(|| media_error(path, "required file is missing"))
}
fn require_nonempty_media(path: &Path, size: u64) -> Result<()> {
    if size == 0 {
        return Err(media_error(path, "empty file"));
    }
    Ok(())
}
fn read_complete(path: &Path, size: u64) -> Result<(Vec<u8>, Complete)> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(size + 1).read_to_end(&mut bytes))
        .map_err(|e| media_error(path, e))?;
    if bytes.len() as u64 != size {
        return Err(media_error(path, "completion marker size changed"));
    }
    let complete = serde_json::from_slice(&bytes).map_err(|e| media_error(path, e))?;
    Ok((bytes, complete))
}
struct Stage(PathBuf);
impl Stage {
    fn new(root: &Path) -> Result<Self> {
        no_symlinks(root)?;
        fs::create_dir_all(root)?;
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let suffix: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let path = root.join(format!(".library-{suffix}"));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn validate(m: &Manifest) -> Result<HashSet<String>> {
    if m.schema != 1 {
        return Err("unsupported library schema".into());
    }
    let mut group_ids = HashSet::new();
    let mut memberships = HashSet::new();
    if m.groups.len() > 100 {
        return Err("too many library groups".into());
    }
    for group in &m.groups {
        crate::organization::validate_group(group)?;
        if !group_ids.insert(&group.id) {
            return Err("duplicate library group".into());
        }
        for subreddit in &group.subreddits {
            if !memberships.insert(subreddit.to_ascii_lowercase()) {
                return Err("conflicting library group memberships".into());
            }
        }
    }
    let mut ids = HashSet::new();
    for t in &m.threads {
        t.validate()?;
        if !safe_id(&t.id) || !ids.insert(t.id.clone()) {
            return Err("invalid or duplicate library thread".into());
        }
    }
    let mut saved = HashSet::new();
    for item in &m.items {
        crate::organization::validate_item(item)?;
        if !ids.contains(&item.id) || !saved.insert(item.id.clone()) {
            return Err("inconsistent saved library metadata".into());
        }
    }
    if ids != saved {
        return Err("library threads must all be saved".into());
    }
    let mut entries = HashSet::from(["manifest.json".to_owned()]);
    for (id, files) in &m.media {
        if !ids.contains(id) || !files.iter().any(|f| f == "complete.json") {
            return Err("inconsistent media metadata".into());
        }
        for file in files {
            if !safe_name(file) || !entries.insert(format!("media/{id}/{file}")) {
                return Err("invalid or duplicate media filename".into());
            }
        }
    }
    if entries.len() > MAX_ENTRIES {
        return Err("too many library entries".into());
    }
    Ok(entries)
}
// Keep in step with media::source_identity: bare Reddit video URLs and the
// HLS/DASH variants can identify the same clip even with different queries.
fn source_identity(value: &str) -> String {
    if let Ok(url) = url::Url::parse(value) {
        let path = url.path().strip_prefix('/').unwrap_or_default();
        let mut parts = path.strip_suffix('/').unwrap_or(path).split('/');
        let clip = parts.next().unwrap_or_default();
        let variant = parts.next();
        if url.scheme() == "https"
            && url.host_str() == Some("v.redd.it")
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && !clip.is_empty()
            && clip.len() <= 64
            && clip.bytes().all(|b| b.is_ascii_alphanumeric())
            && matches!(variant, None | Some("HLSPlaylist.m3u8" | "DASHPlaylist.mpd"))
            && parts.next().is_none()
        {
            return format!("https://v.redd.it/{clip}");
        }
    }
    value.to_string()
}
// Called with an already validated archive manifest. Return the original
// bytes so export can write exactly what passed these checks.
fn validated_complete(path: &Path, size: u64, thread: &Thread, files: &[String]) -> Result<Vec<u8>> {
    let (bytes, complete) = read_complete(path, size)?;
    let dir = path.parent().ok_or("invalid completion marker path")?;
    let expected: HashSet<_> = files
        .iter()
        .map(String::as_str)
        .filter(|f| *f != "complete.json")
        .collect();
    if complete.files.len() != expected.len()
        || complete.files.iter().map(String::as_str).collect::<HashSet<_>>() != expected
    {
        return Err(media_error(path, "inconsistent completed media manifest"));
    }
    if complete.sources.is_empty() && complete.files.is_empty() {
        if thread.source.as_deref() != Some("linked")
            && thread.media_urls.is_empty()
            && crate::media::sources(thread).is_empty()
        {
            return Ok(bytes);
        }
        return Err(media_error(path, "inconsistent completed media manifest"));
    }
    if complete.sources.is_empty() {
        return Err(media_error(path, "inconsistent completed media manifest"));
    }
    let matches = if thread.source.as_deref() == Some("linked") {
        thread
            .link_url
            .as_ref()
            .is_some_and(|url| complete.sources.as_slice() == std::slice::from_ref(url))
    } else {
        cached_marker_matches(dir, size, thread, &complete)
    };
    if !matches {
        return Err(media_error(path, "completed media does not match saved thread"));
    }
    Ok(bytes)
}
// Mirror media::checked_manifest on the parsed snapshot. Bundle validation
// already checked safe paths and IDs.
fn cached_marker_matches(dir: &Path, size: u64, thread: &Thread, marker: &Complete) -> bool {
    if size > MAX_CACHED_MARKER {
        return false;
    }
    let sources = crate::media::sources(thread);
    if !marker
        .sources
        .iter()
        .map(|s| source_identity(s))
        .eq(sources.iter().map(|s| source_identity(s)))
    {
        return false;
    }
    let mut retained = false;
    for name in &marker.files {
        if fs::symlink_metadata(dir.join(name))
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0 && meta.len() <= MAX_FILE)
        {
            retained = true;
        } else if !name.ends_with(".poster.jpg") {
            return false;
        }
    }
    retained
}
fn absolute_path(path: &Path) -> Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component.as_os_str()),
        }
    }
    Ok(normalized)
}
fn export_destination(root: &Path, output: &Path) -> Result<PathBuf> {
    no_symlinks(root)?;
    no_symlinks(output)?;
    let root = absolute_path(root)?;
    let output = absolute_path(output)?;
    if let Ok(relative) = output.strip_prefix(&root) {
        // Permit a new top-level ZIP backup, never artifacts inside managed
        // browser, CA, media, diagnostics or other application directories.
        if relative.components().count() != 1
            || !relative
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            return Err("Export destination overlaps application data".into());
        }
    }
    if output.try_exists()? {
        return Err("Export destination already exists".into());
    }
    Ok(output)
}
pub fn export(root: &Path, output: &Path) -> Result<Value> {
    let output = export_destination(root, output)?;
    no_symlinks(&root.join("cache.sqlite"))?;
    let cache = Cache::open(root.join("cache.sqlite"))?;
    let items = cache.saved_items()?;
    let mut m = Manifest {
        schema: 1,
        groups: cache.groups()?,
        items,
        threads: vec![],
        media: BTreeMap::new(),
    };
    for item in &m.items {
        let t = cache.read(&item.id)?.ok_or("saved thread is unavailable")?;
        if !safe_id(&t.id) {
            return Err("invalid saved thread id".into());
        }
        let complete_path = root.join("media").join(&t.id).join("complete.json");
        // Only a local completion marker declares bundled media. Remote URLs
        // and source labels can survive a metadata-only save or legacy import.
        if let Some(size) = regular_size_if_present(&complete_path)? {
            // This read is for enumeration only. Validate the bytes to be
            // archived against the resulting manifest before publishing.
            let (_, complete) = read_complete(&complete_path, size)?;
            let mut files = complete.files;
            files.push("complete.json".into());
            m.media.insert(t.id.clone(), files);
        }
        m.threads.push(t);
    }
    validate(&m)?;
    let mut media = Vec::new();
    for (id, files) in &m.media {
        for name in files {
            // Backup requires every listed file, including generated posters
            // that playback can skip.
            let path = root.join(format!("media/{id}/{name}"));
            let size = regular(&path)?;
            require_nonempty_media(&path, size)?;
            media.push((id, name, size));
        }
    }
    // Older schema-1 importers reject unknown comment fields. Keep the display
    // parent and omit source ancestry and sort metadata in archive copies only.
    for thread in &mut m.threads {
        for comment in &mut thread.comments {
            comment.source_parent_id = None;
            comment.score = None;
            comment.created = None;
            comment.video_url = None;
        }
    }
    let manifest = serde_json::to_vec(&m)?;
    if manifest.len() as u64 > MAX_FILE {
        return Err("library manifest too large".into());
    }
    let mut total = manifest.len() as u64;
    for (_, _, size) in &media {
        total = total.checked_add(*size).ok_or("library too large")?;
    }
    if total > MAX_TOTAL {
        return Err("library exceeds expanded size limit".into());
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let stage = Stage::new(parent)?;
    let tmp = stage.0.join("bundle.zip");
    let mut zip = ZipWriter::new(File::create(&tmp)?);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o600);
    zip.start_file("manifest.json", options)?;
    zip.write_all(&manifest)?;
    let mut written = manifest.len() as u64;
    for (id, name, expected) in media {
        let entry = format!("media/{id}/{name}");
        let path = root.join(&entry);
        zip.start_file(entry, options)?;
        let copied = if name == "complete.json" {
            if regular(&path)? != expected {
                return Err(media_error(&path, "file size changed during export"));
            }
            let thread = m
                .threads
                .iter()
                .find(|t| &t.id == id)
                .ok_or("missing media thread")?;
            let bytes = validated_complete(&path, expected, thread, &m.media[id])?;
            // The archive is still private. Write the validated buffer, never
            // reopen the live marker for copying.
            zip.write_all(&bytes)?;
            bytes.len() as u64
        } else {
            let file = File::open(&path).map_err(|e| media_error(&path, e))?;
            std::io::copy(&mut file.take(MAX_FILE + 1), &mut zip)
                .map_err(|e| media_error(&path, e))?
        };
        written += copied;
        if copied != expected || copied > MAX_FILE || written > MAX_TOTAL {
            return Err(media_error(&path, "file size changed during export"));
        }
    }
    zip.finish()?.sync_all()?;
    fs::hard_link(&tmp, &output)?;
    Ok(json!({"threads":m.threads.len(),"media":m.media.len(),"bytes":total,"path":output}))
}
// zip 2 normalizes duplicate central-directory names into one map entry.
// Count the original records as well, so a duplicate cannot disappear before
// the ordinary per-entry validation below.
fn check_central_directory(input: &Path, start: u64, unique_count: usize) -> Result<()> {
    let mut file = File::open(input)?;
    let end = file.metadata()?.len();
    file.seek(SeekFrom::Start(start))?;
    let mut count = 0;
    loop {
        let mut signature = [0; 4];
        file.read_exact(&mut signature)?;
        if signature != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        count += 1;
        if count > MAX_ENTRIES {
            return Err("too many library ZIP records".into());
        }
        let mut header = [0; 42];
        file.read_exact(&mut header)?;
        let skip: u64 = [24, 26, 28]
            .iter()
            .map(|&i| u16::from_le_bytes([header[i], header[i + 1]]) as u64)
            .sum();
        let position = file
            .stream_position()?
            .checked_add(skip)
            .ok_or("invalid ZIP central directory")?;
        if position > end {
            return Err("truncated ZIP central directory".into());
        }
        file.seek(SeekFrom::Start(position))?;
    }
    if count != unique_count {
        return Err("duplicate library ZIP names".into());
    }
    Ok(())
}
fn media_directory_exists(path: &Path) -> Result<bool> {
    no_symlinks(path).map_err(|e| media_error(path, e))?;
    match existing_metadata(path)? {
        Some(meta) if meta.is_dir() => Ok(true),
        Some(_) => Err(media_error(path, "not a media directory")),
        None => Ok(false),
    }
}
#[derive(Default)]
struct MediaChanges {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
}
impl MediaChanges {
    fn create_dir(&mut self, path: PathBuf) -> Result<()> {
        no_symlinks(&path).map_err(|e| media_error(&path, e))?;
        // Unlike rename, create_dir cannot replace an existing empty directory.
        fs::create_dir(&path).map_err(|e| media_error(&path, e))?;
        self.dirs.push(path);
        Ok(())
    }

    fn publish(&mut self, source: &Path, target: PathBuf) -> Result<()> {
        self.publish_with(
            source,
            target,
            |from, to| fs::hard_link(from, to),
            io::copy::<File, File>,
        )
    }

    fn publish_with(
        &mut self,
        source: &Path,
        target: PathBuf,
        try_link: impl FnOnce(&Path, &Path) -> io::Result<()>,
        copy: impl FnOnce(&mut File, &mut File) -> io::Result<u64>,
    ) -> Result<()> {
        no_symlinks(&target).map_err(|e| media_error(&target, e))?;
        match try_link(source, &target) {
            Ok(()) => {
                self.files.push(target);
                return Ok(());
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                return Err(media_error(&target, e));
            }
            Err(_) => {}
        }

        // Filesystems don't agree on how to report unavailable links (some
        // return permission denied). Unlike a portable rename, exclusive
        // creation rejects conflicts even if the hard-link error was ambiguous.
        let mut input = File::open(source).map_err(|e| media_error(source, e))?;
        let tracked = target.clone();
        let mut output = File::create_new(&target).map_err(|e| media_error(&target, e))?;
        // A failed copy can leave partial bytes. Track before writing;
        // intermediate files rely on the caller's media serialization.
        self.files.push(tracked);
        copy(&mut input, &mut output).map_err(|e| media_error(&target, e))?;
        Ok(())
    }

    fn rollback(self, original: Box<dyn Error>) -> Box<dyn Error> {
        // Reverse publication within each list: markers before their assets,
        // and child directories before their parents. Never recurse here.
        let mut failures = Vec::new();
        for path in self.files.into_iter().rev() {
            if let Err(e) = fs::remove_file(&path) {
                failures.push(media_error(&path, e));
            }
        }
        for path in self.dirs.into_iter().rev() {
            if let Err(e) = fs::remove_dir(&path) {
                failures.push(media_error(&path, e));
            }
        }
        if failures.is_empty() {
            original
        } else {
            Box::new(RollbackError { original, failures })
        }
    }
}

#[derive(Debug)]
struct RollbackError {
    original: Box<dyn Error>,
    failures: Vec<Box<dyn Error>>,
}
impl std::fmt::Display for RollbackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}; media rollback failed", self.original)?;
        for failure in &self.failures {
            write!(f, ": {failure}")?;
        }
        Ok(())
    }
}
impl Error for RollbackError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(self.original.as_ref())
    }
}

pub fn import(root: &Path, input: &Path) -> Result<Value> {
    import_with(root, input, MediaChanges::publish)
}

fn import_with(
    root: &Path,
    input: &Path,
    mut publish: impl FnMut(&mut MediaChanges, &Path, PathBuf) -> Result<()>,
) -> Result<Value> {
    let mut zip = ZipArchive::new(File::open(input)?)?;
    check_central_directory(input, zip.central_directory_start(), zip.len())?;
    if zip.len() > MAX_ENTRIES {
        return Err("too many library entries".into());
    }
    let mut names = HashSet::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let file = zip.by_index(i)?;
        let name = file.name();
        if file.is_dir()
            || file.enclosed_name().is_none()
            || name.contains('\\')
            || name.split('/').any(|p| !safe_name(p))
            || !names.insert(name.to_owned())
            || file.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000)
            || file.size() > MAX_FILE
        {
            return Err("unsafe library ZIP entry".into());
        }
        total = total.checked_add(file.size()).ok_or("library too large")?;
        if total > MAX_TOTAL {
            return Err("library exceeds expanded size limit".into());
        }
    }
    let mut data = vec![];
    zip.by_name("manifest.json")?
        .take(MAX_FILE + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_FILE {
        return Err("library manifest too large".into());
    }
    let m: Manifest = serde_json::from_slice(&data)?;
    if validate(&m)? != names {
        return Err("ZIP contents do not match library manifest".into());
    }
    let stage = Stage::new(root)?;
    let mut actual_total = 0;
    for name in &names {
        let path = stage.0.join(name);
        fs::create_dir_all(path.parent().ok_or("invalid entry")?)?;
        let mut file = zip.by_name(name)?;
        let expected = file.size();
        let count = std::io::copy(
            &mut file.by_ref().take(MAX_FILE + 1),
            &mut File::create_new(path)?,
        )?;
        // After the manifest match, every other entry is declared media.
        if name != "manifest.json" {
            require_nonempty_media(Path::new(name), count)?;
        }
        actual_total += count;
        if count != expected || count > MAX_FILE || actual_total > MAX_TOTAL {
            return Err("invalid expanded library size".into());
        }
    }
    // Schema 1 may omit media for a saved thread. Restore only what this ZIP
    // promises, not media inferred from the thread's remote URLs.
    let stage_media = stage.0.join("media");
    for (id, files) in &m.media {
        let marker = stage_media.join(id).join("complete.json");
        let thread = m
            .threads
            .iter()
            .find(|t| &t.id == id)
            .ok_or("missing media thread")?;
        validated_complete(&marker, regular(&marker)?, thread, files)?;
    }
    let media_root = root.join("media");
    let mut new_dirs = Vec::new();
    if !media_directory_exists(&media_root)? {
        new_dirs.push(media_root.clone());
    }
    let mut installs = Vec::new();
    // Check the entire bundle before publishing even one missing file.
    for (id, files) in &m.media {
        let target = media_root.join(id);
        let exists = media_directory_exists(&target)?;
        let staged = stage_media.join(id);
        // If the marker is missing too, publish it only after the assets.
        let assets = files
            .iter()
            .map(String::as_str)
            .filter(|f| *f != "complete.json");
        for file in assets.chain(std::iter::once("complete.json")) {
            let path = target.join(file);
            let source = staged.join(file);
            if !exists || regular_size_if_present(&path)?.is_none() {
                installs.push((source, path));
                continue;
            }
            if fs::read(&path).map_err(|e| media_error(&path, e))? != fs::read(source)? {
                return Err(media_error(
                    &path,
                    "existing media conflicts with imported library",
                ));
            }
        }
        if !exists {
            new_dirs.push(target);
        }
    }
    let db_path = root.join("cache.sqlite");
    no_symlinks(&db_path)?;
    let mut changes = MediaChanges::default();
    let apply = (|| -> Result<()> {
        for path in new_dirs {
            changes.create_dir(path)?;
        }
        for (source, target) in installs {
            publish(&mut changes, &source, target)?;
        }
        // Do not open the database here until filesystem publication succeeds.
        // Cache::open may leave a fresh or migrated schema on later failure;
        // the logical library merge rolls back, not database initialization.
        no_symlinks(&db_path)?;
        Cache::open(&db_path)?.import_library(&m.threads, &m.groups, &m.items)
    })();
    if let Err(error) = apply {
        return Err(changes.rollback(error));
    }
    Ok(json!({"threads":m.threads.len(),"media":m.media.len(),"bytes":total}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage() -> Stage {
        Stage::new(&std::env::temp_dir().canonicalize().unwrap()).unwrap()
    }

    #[test]
    fn validated_marker_keeps_exact_bytes_and_checks_video_identity() {
        let stage = stage();
        let path = stage.0.join("complete.json");
        let original = br#"{ "files": ["video.mp4"], "sources": ["https://v.redd.it/abc/DASHPlaylist.mpd?old=1"] }"#;
        let changed = br#"{ "files": ["video.mp4"], "sources": ["https://v.redd.it/xyz/DASHPlaylist.mpd?old=1"] }"#;
        fs::write(&path, original).unwrap();
        fs::write(stage.0.join("video.mp4"), b"media").unwrap();
        let thread: Thread = serde_json::from_value(json!({
            "id": "t3_test", "subreddit": "test", "title": "Test", "body": "",
            "captured_at": 0, "comments": [], "missing": [],
            "media_urls": ["https://v.redd.it/abc/HLSPlaylist.m3u8?new=2"],
        }))
        .unwrap();
        let files = ["complete.json".into(), "video.mp4".into()];
        let size = regular(&path).unwrap();
        let snapshot = validated_complete(&path, size, &thread, &files).unwrap();
        fs::write(&path, changed).unwrap();
        assert_eq!(snapshot.as_slice(), original.as_slice());
        assert_eq!(regular(&path).unwrap(), size);
        assert!(validated_complete(&path, size, &thread, &files).is_err());

        let mut oversized = original.to_vec();
        oversized.resize(MAX_CACHED_MARKER as usize + 1, b' ');
        fs::write(&path, &oversized).unwrap();
        assert!(validated_complete(&path, oversized.len() as u64, &thread, &files).is_err());
    }

    const RESTORED_ASSET: &[u8] = b"archived image";
    const RESTORED_MARKER: &[u8] =
        br#"{"sources":["https://i.redd.it/example.jpg"],"files":["image.jpg"]}"#;

    fn write_restore_zip(path: &Path) {
        let manifest = json!({
            "schema": 1,
            "groups": [],
            "items": [{"id": "t3_test", "kind": "image", "collection": "Backup",
                       "keep_forever": true, "saved_at": 0}],
            "threads": [{"id": "t3_test", "subreddit": "test", "title": "Test", "body": "",
                         "captured_at": 0, "comments": [], "missing": [],
                         "media_urls": ["https://i.redd.it/example.jpg"]}],
            "media": {"t3_test": ["complete.json", "image.jpg"]},
        });
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let mut zip = ZipWriter::new(File::create_new(path).unwrap());
        for (name, bytes) in [
            ("manifest.json", manifest.as_slice()),
            ("media/t3_test/complete.json", RESTORED_MARKER),
            ("media/t3_test/image.jpg", RESTORED_ASSET),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn unsupported_link(_: &Path, _: &Path) -> io::Result<()> {
        Err(ErrorKind::Unsupported.into())
    }

    #[test]
    fn fresh_restore_copies_assets_before_marker_when_links_are_unavailable() {
        let stage = stage();
        let archive = stage.0.join("backup.zip");
        write_restore_zip(&archive);
        let root = stage.0.join("restored");
        let dir = root.join("media/t3_test");
        let mut order = Vec::new();
        let result = import_with(&root, &archive, |changes, source, target| {
            assert!(!dir.join("complete.json").exists());
            if target == dir.join("complete.json") {
                assert_eq!(fs::read(dir.join("image.jpg")).unwrap(), RESTORED_ASSET);
            }
            order.push(target.clone());
            changes.publish_with(source, target, unsupported_link, io::copy::<File, File>)
        })
        .unwrap();
        assert_eq!(order, vec![dir.join("image.jpg"), dir.join("complete.json")]);
        assert_eq!(result["media"].as_u64(), Some(1));
        assert_eq!(fs::read(dir.join("image.jpg")).unwrap(), RESTORED_ASSET);
        assert_eq!(fs::read(dir.join("complete.json")).unwrap(), RESTORED_MARKER);
        let cache = Cache::open(root.join("cache.sqlite")).unwrap();
        let items = cache.saved_items().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "t3_test");
    }

    #[test]
    fn restore_rolls_back_partial_asset_or_marker_copy() {
        let stage = stage();
        let archive = stage.0.join("backup.zip");
        write_restore_zip(&archive);
        let root = stage.0.join("restored");
        for name in ["image.jpg", "complete.json"] {
            let failed_path = root.join("media/t3_test").join(name);
            let error = import_with(&root, &archive, |changes, source, target| {
                let fail_copy = target == failed_path;
                changes.publish_with(source, target, unsupported_link, |from, to| {
                    if fail_copy {
                        let mut prefix = [0; 3];
                        from.read_exact(&mut prefix)?;
                        to.write_all(&prefix)?;
                        assert_eq!(fs::metadata(&failed_path)?.len(), 3);
                        return Err(io::Error::other("test partial copy failure"));
                    }
                    io::copy(from, to)
                })
            })
            .unwrap_err()
            .to_string();
            assert!(
                error.contains(name) && error.contains("test partial copy failure"),
                "{error}"
            );
            assert!(!error.contains("rollback failed"), "{error}");
            assert!(!root.join("media").exists());
            assert!(!root.join("cache.sqlite").exists());
            assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        }
    }

    #[test]
    fn publication_does_not_replace_or_track_existing_paths() {
        let stage = stage();
        let dir = stage.0.join("existing");
        let target = stage.0.join("existing.jpg");
        let source = stage.0.join("staged.jpg");
        fs::create_dir(&dir).unwrap();
        fs::write(&target, b"existing").unwrap();
        fs::write(&source, b"staged").unwrap();
        let mut changes = MediaChanges::default();
        assert!(changes.create_dir(dir.clone()).is_err());
        let error = changes.publish(&source, target.clone()).unwrap_err();
        let original = error.to_string();
        assert_eq!(changes.rollback(error).to_string(), original);
        assert!(dir.is_dir());
        assert_eq!(fs::read(target).unwrap(), b"existing");
    }

    #[test]
    fn fallback_does_not_replace_or_track_existing_file() {
        let stage = stage();
        let source = stage.0.join("staged.jpg");
        let target = stage.0.join("existing.jpg");
        fs::write(&source, b"staged").unwrap();
        fs::write(&target, b"existing").unwrap();
        let mut changes = MediaChanges::default();
        let error = changes
            .publish_with(&source, target.clone(), unsupported_link, |_, _| {
                panic!("copy must not run for an existing destination")
            })
            .unwrap_err();
        let original = error.to_string();
        assert_eq!(changes.rollback(error).to_string(), original);
        assert_eq!(fs::read(target).unwrap(), b"existing");
    }

    #[test]
    fn rollback_leaves_untracked_files_and_reports_cleanup_failure() {
        let stage = stage();
        let dir = stage.0.join("published");
        let asset = dir.join("asset.jpg");
        let untracked = dir.join("untracked.jpg");
        let source = stage.0.join("staged.jpg");
        fs::write(&source, b"staged").unwrap();
        let mut changes = MediaChanges::default();
        changes.create_dir(dir.clone()).unwrap();
        changes.publish(&source, asset.clone()).unwrap();
        fs::write(&untracked, b"keep me").unwrap();
        let error = changes.rollback("original import error".into());
        let message = error.to_string();
        assert!(message.contains("original import error"), "{message}");
        assert!(message.contains("media rollback failed"), "{message}");
        assert!(message.contains("published"), "{message}");
        assert_eq!(error.source().unwrap().to_string(), "original import error");
        assert!(!asset.exists());
        assert_eq!(fs::read(untracked).unwrap(), b"keep me");
    }
}

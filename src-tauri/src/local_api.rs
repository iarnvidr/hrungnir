//! Local, versioned JSON-line API for native clients.
use reddit_offline::desktop::DesktopStore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_LINE: usize = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_WORKERS: usize = 4;
// The store counts brackets and commas; reserve everything outside the array.
const LIST_ARRAY_BUDGET: usize = MAX_LINE - (b"{\"v\":1,\"ok\":true,\"data\":[]}\n".len() - 2);

fn failure(error: &str) -> Value {
    json!({"v": 1, "ok": false, "error": error})
}

fn handle(request: &Value, store: &DesktopStore, deadline: Instant) -> Value {
    if request.get("v").and_then(Value::as_u64) != Some(1) {
        return failure("unsupported protocol version");
    }
    let result = match request.get("op").and_then(Value::as_str) {
        Some("ping") => Ok(json!({"pong": true})),
        Some("library_list") => {
            let limit = request.get("limit").and_then(Value::as_u64).unwrap_or(100);
            store
                .library_list(limit.min(500) as usize, LIST_ARRAY_BUDGET, deadline)
                .map(Value::Array)
        }
        Some("search_cached") => {
            let query = request.get("query").and_then(Value::as_str).unwrap_or("");
            store
                .search_read_only(query, 100, LIST_ARRAY_BUDGET, deadline)
                .map(|hits| json!(hits))
        }
        _ => return failure("unknown operation"),
    };
    match result {
        Ok(data) => json!({"v": 1, "ok": true, "data": data}),
        Err(_) => failure("backend unavailable"),
    }
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    let time = deadline.saturating_duration_since(Instant::now());
    if time.is_zero() {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "local API deadline"));
    }
    Ok(time)
}

fn read_response(stream: &mut UnixStream, store: &DesktopStore, deadline: Instant) -> Value {
    let mut line = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        if remaining(deadline)
            .and_then(|time| stream.set_read_timeout(Some(time)))
            .is_err()
        {
            return failure("incomplete request");
        }
        let count = match stream.read(&mut chunk) {
            Ok(0) => return failure("incomplete request"),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return failure("incomplete request"),
        };
        let newline = chunk[..count].iter().position(|&byte| byte == b'\n');
        let end = newline.unwrap_or(count);
        if line.len() + end > MAX_LINE {
            return failure("request too large");
        }
        line.extend_from_slice(&chunk[..end]);
        if newline.is_some() {
            return match serde_json::from_slice::<Value>(&line) {
                Ok(request) => handle(&request, store, deadline),
                Err(_) => failure("invalid request"),
            };
        }
    }
}

fn encode_response(response: &Value) -> Result<Vec<u8>, serde_json::Error> {
    let mut encoded = serde_json::to_vec(response)?;
    encoded.push(b'\n');
    if encoded.len() > MAX_LINE {
        return Ok(b"{\"v\":1,\"ok\":false,\"error\":\"response too large\"}\n".to_vec());
    }
    Ok(encoded)
}

fn serve(mut stream: UnixStream, store: &DesktopStore, deadline: Instant) -> io::Result<()> {
    // An accepted stream need not inherit the listener's blocking mode.
    stream.set_nonblocking(false)?;
    let response = read_response(&mut stream, store, deadline);
    remaining(deadline)?;
    let encoded = encode_response(&response).map_err(io::Error::other)?;
    let mut pending = encoded.as_slice();
    while !pending.is_empty() {
        stream.set_write_timeout(Some(remaining(deadline)?))?;
        match stream.write(pending) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => pending = &pending[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn denied(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

fn same_entry(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

fn check_temp_ancestors(path: &Path, uid: u32) -> io::Result<()> {
    // Work top-down, on the canonical path we will actually use. A shared
    // writable parent is safe only when sticky, and each next component must
    // be owned by this user or root. This also covers a user-selected TMPDIR.
    let mut ancestor = PathBuf::new();
    for component in path.components() {
        ancestor.push(component);
        let meta = fs::symlink_metadata(&ancestor)?;
        if !meta.is_dir()
            || (meta.uid() != 0 && meta.uid() != uid)
            || (meta.mode() & 0o022 != 0 && meta.mode() & 0o1000 == 0)
        {
            return Err(denied("unsafe local API temporary directory ancestry"));
        }
    }
    Ok(())
}

fn probe_owner(
    dir: &Path,
    verify_parent: impl FnOnce(u32) -> io::Result<()>,
) -> io::Result<u32> {
    // An exclusively created file's owner identifies the process, even if the
    // data root belongs to somebody else. Don't trust an existing pathname or
    // look up the probe by name to determine the uid. Until the parent is
    // verified, do not subsequently operate on any name in it (even to unlink).
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
    let path = dir.join(format!(".hrungnir-uid-{:032x}", u128::from_ne_bytes(nonce)));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    let meta = file.metadata()?;
    verify_parent(meta.uid())?;
    if !same_entry(&fs::symlink_metadata(&path)?, &meta) {
        return Err(denied("local API owner probe was replaced"));
    }
    fs::remove_file(path)?;
    Ok(meta.uid())
}

fn effective_uid(temp: &Path) -> io::Result<u32> {
    probe_owner(temp, |uid| check_temp_ancestors(temp, uid))
}

fn socket_path(root: &Path, temp: &Path, uid: u32) -> io::Result<PathBuf> {
    let canonical = root.canonicalize()?;
    let mut hash = Sha256::new();
    hash.update(uid.to_be_bytes());
    hash.update(canonical.as_os_str().as_encoded_bytes());
    let key = format!("{:x}", hash.finalize());
    Ok(temp.join(format!("hrungnir-{}", &key[..24])).join("api.sock"))
}

fn check_private_dir(dir: &Path, uid: u32) -> io::Result<Metadata> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o7777 != 0o700 {
        return Err(denied("unsafe local API endpoint directory"));
    }
    Ok(meta)
}

fn valid_lock(meta: &Metadata, uid: u32) -> bool {
    meta.is_file() && meta.uid() == uid && meta.mode() & 0o7777 == 0o600 && meta.nlink() == 1
}

fn lock_endpoint(dir: &Path, owner: u32) -> io::Result<File> {
    let path = dir.join("listener.lock");
    // Never unlink the lockfile: every instance must lock the same inode.
    let lock = match OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(lock) => lock,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            // Never follow a symlink or open a special file left at this name.
            let meta = fs::symlink_metadata(&path)?;
            if !valid_lock(&meta, owner) {
                return Err(denied("unsafe local API lock file"));
            }
            let lock = OpenOptions::new().read(true).write(true).open(&path)?;
            if !same_entry(&lock.metadata()?, &meta) {
                return Err(denied("local API lock file was replaced"));
            }
            lock
        }
        Err(error) => return Err(error),
    };
    if !valid_lock(&lock.metadata()?, owner) {
        return Err(denied("unsafe local API lock file"));
    }
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "local API endpoint is locked",
        )),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

struct SocketEntry {
    path: PathBuf,
    identity: Metadata,
}

impl Drop for SocketEntry {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path) {
            if meta.file_type().is_socket() && same_entry(&meta, &self.identity) {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

struct Endpoint {
    // Keep the lock and bound listener alive while the pathname guard drops.
    _socket: SocketEntry,
    listener: UnixListener,
    _lock: File,
}

impl Endpoint {
    fn bind(path: PathBuf, uid: u32) -> io::Result<Self> {
        let dir = path.parent().expect("socket path has an endpoint directory");
        match DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
        let meta = check_private_dir(dir, uid)?;
        let lock = lock_endpoint(dir, meta.uid())?;
        // Confirm ownership with a newly created file inside the verified
        // namespace as well, even when reusing an existing lock file.
        if probe_owner(dir, |_| Ok(()))? != meta.uid() {
            return Err(denied("local API directory owner differs from file owner"));
        }
        // UnixListener::bind fails if anything is already here. On a crash,
        // leave stale entries in place rather than guessing what can be removed.
        let listener = UnixListener::bind(&path)?;
        let identity = fs::symlink_metadata(&path)?;
        if !identity.file_type().is_socket() || identity.uid() != uid {
            return Err(denied("unsafe local API socket entry"));
        }
        let socket = SocketEntry { path, identity };
        fs::set_permissions(&socket.path, fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            _socket: socket,
            listener,
            _lock: lock,
        })
    }
}

struct WorkerSlot(Arc<AtomicUsize>);

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn listen(endpoint: Endpoint, store: DesktopStore, stop: &AtomicBool) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Acquire) {
        match endpoint.listener.accept() {
            Ok((stream, _)) => {
                let deadline = Instant::now() + REQUEST_TIMEOUT;
                let previous = active.fetch_add(1, Ordering::Relaxed);
                let slot = WorkerSlot(Arc::clone(&active));
                if previous >= MAX_WORKERS {
                    continue;
                }
                let store = store.clone();
                // The slot and stream are also dropped if spawning fails.
                let _ = thread::Builder::new().spawn(move || {
                    let _slot = slot;
                    let _ = serve(stream, &store, deadline);
                });
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::park_timeout(Duration::from_millis(25));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

pub(super) struct Server {
    stop: Arc<AtomicBool>,
    listener: Mutex<Option<JoinHandle<()>>>,
}

impl Server {
    fn launch(endpoint: Endpoint, store: DesktopStore) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let listener = thread::Builder::new().spawn(move || listen(endpoint, store, &flag))?;
        Ok(Self {
            stop,
            listener: Mutex::new(Some(listener)),
        })
    }

    pub(super) fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        let mut listener = self
            .listener
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(worker) = listener.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub(super) fn start(root: &Path, store: DesktopStore) -> io::Result<Server> {
    let temp = std::env::temp_dir().canonicalize()?;
    let uid = effective_uid(&temp)?;
    let path = socket_path(root, &temp, uid)?;
    Server::launch(Endpoint::bind(path, uid)?, store)
}

#[cfg(unix)]
#[derive(Debug)]
pub enum ClientError {
    NotRunning,
    Io(io::Error),
    Protocol(String),
}

#[cfg(unix)]
impl std::fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => write!(formatter, "Hrungnir is not running"),
            Self::Io(error) => write!(formatter, "local API I/O error: {error}"),
            Self::Protocol(error) => write!(formatter, "local API protocol error: {error}"),
        }
    }
}

#[cfg(unix)]
pub fn client(root: &Path, request: &Value) -> Result<Value, ClientError> {
    let temp = std::env::temp_dir().canonicalize().map_err(ClientError::Io)?;
    let uid = effective_uid(&temp).map_err(ClientError::Io)?;
    let path = socket_path(root, &temp, uid).map_err(ClientError::Io)?;
    check_private_dir(path.parent().ok_or_else(|| ClientError::Protocol("invalid socket path".into()))?, uid).map_err(ClientError::Io)?;
    let socket = fs::symlink_metadata(&path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound { ClientError::NotRunning } else { ClientError::Io(error) }
    })?;
    if !socket.file_type().is_socket() || socket.uid() != uid || socket.mode() & 0o7777 != 0o600 {
        return Err(ClientError::Io(denied("unsafe local API socket")));
    }
    let mut stream = UnixStream::connect(&path).map_err(|error| {
        if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) { ClientError::NotRunning } else { ClientError::Io(error) }
    })?;
    stream.set_read_timeout(Some(REQUEST_TIMEOUT)).map_err(ClientError::Io)?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT)).map_err(ClientError::Io)?;
    let mut encoded = serde_json::to_vec(request).map_err(|error| ClientError::Protocol(error.to_string()))?;
    encoded.push(b'\\n');
    stream.write_all(&encoded).map_err(ClientError::Io)?;
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() <= MAX_LINE {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) if byte[0] == b'\\n' => break,
            Ok(_) => line.push(byte[0]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(ClientError::Io(error)),
        }
    }
    if line.len() > MAX_LINE { return Err(ClientError::Protocol("response too large".into())); }
    let response: Value = serde_json::from_slice(&line).map_err(|error| ClientError::Protocol(error.to_string()))?;
    if response.get("v").and_then(Value::as_u64) != Some(1) { return Err(ClientError::Protocol("unsupported response version".into())); }
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(ClientError::Protocol(response.get("error").and_then(Value::as_str).unwrap_or("request failed").to_owned()));
    }
    Ok(response.get("data").cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reddit_offline::{Cache, Thread};
    use std::net::Shutdown;
    use std::os::unix::fs::symlink;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let mut nonce = [0; 8];
            getrandom::fill(&mut nonce).unwrap();
            let path = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("hr-test-{:016x}", u64::from_ne_bytes(nonce)));
            DirBuilder::new().mode(0o700).create(&path).unwrap();
            Self(path)
        }

        fn store(&self) -> DesktopStore {
            DesktopStore::new(self.0.join("cache.sqlite"))
        }

        fn endpoint_path(&self) -> PathBuf {
            self.0.join("endpoint/api.sock")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn deadline() -> Instant {
        Instant::now() + REQUEST_TIMEOUT
    }

    #[test]
    fn client_round_trips_supported_operations() {
        let dir = TestDir::new();
        let server = start(&dir.0, dir.store()).unwrap();
        assert_eq!(client(&dir.0, &json!({"v":1,"op":"ping"})).unwrap()["pong"], true);
        assert!(client(&dir.0, &json!({"v":1,"op":"library_list"})).unwrap().is_array());
        assert!(client(&dir.0, &json!({"v":1,"op":"search_cached","query":"nothing"})).unwrap().is_array());
        server.shutdown();
    }

    #[test]
    fn missing_socket_reports_not_running() {
        let dir = TestDir::new();
        assert!(matches!(client(&dir.0, &json!({"v":1,"op":"ping"})), Err(ClientError::NotRunning)));
    }

    #[test]
    fn ping_round_trip_handler() {
        let dir = TestDir::new();
        assert_eq!(handle(&json!({"v": 1, "op": "ping"}), &dir.store(), deadline())["data"]["pong"], true);
    }

    #[test]
    fn socket_path_uses_effective_uid_and_canonical_data_root() {
        let dir = TestDir::new();
        let uid = effective_uid(&dir.0).unwrap();
        assert_eq!(uid, fs::metadata(&dir.0).unwrap().uid());
        let path = socket_path(&dir.0, &dir.0, uid).unwrap();
        let alias = dir.0.join("alias");
        symlink(&dir.0, &alias).unwrap();
        assert_eq!(path, socket_path(&alias, &dir.0, uid).unwrap());
        assert_ne!(path, socket_path(&dir.0, &dir.0, uid ^ 1).unwrap());
        assert!(path.starts_with(&dir.0));
        assert!(path.parent().unwrap().file_name().unwrap().as_encoded_bytes().starts_with(b"hrungnir-"));
    }

    #[test]
    fn oversized_request_rejected() {
        let dir = TestDir::new();
        let (mut client, server) = UnixStream::pair().unwrap();
        let store = dir.store();
        let worker = thread::spawn(move || serve(server, &store, deadline()).unwrap());
        client.write_all(&vec![b'x'; MAX_LINE + 1]).unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        worker.join().unwrap();
        assert!(response.contains("request too large"));
    }

    #[test]
    fn unknown_operation_rejected() {
        let dir = TestDir::new();
        assert_eq!(handle(&json!({"v": 1, "op": "other"}), &dir.store(), deadline())["ok"], false);
    }

    #[test]
    fn rejects_wrong_owner_mode_and_symlink_directories() {
        let dir = TestDir::new();
        let path = dir.endpoint_path();
        let parent = path.parent().unwrap();
        let uid = effective_uid(&dir.0).unwrap();
        DirBuilder::new().mode(0o700).create(parent).unwrap();
        assert_eq!(check_private_dir(parent, uid ^ 1).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        fs::set_permissions(parent, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(Endpoint::bind(path.clone(), uid).err().unwrap().kind(), io::ErrorKind::PermissionDenied);
        fs::remove_dir(parent).unwrap();
        symlink(&dir.0, parent).unwrap();
        assert_eq!(Endpoint::bind(path.clone(), uid).err().unwrap().kind(), io::ErrorKind::PermissionDenied);
        assert!(!dir.0.join("api.sock").exists());
    }

    #[test]
    fn listener_is_exclusive_and_orderly_shutdown_allows_restart() {
        let dir = TestDir::new();
        let path = dir.endpoint_path();
        let uid = effective_uid(&dir.0).unwrap();
        let first = Endpoint::bind(path.clone(), uid).unwrap();
        let server = Server::launch(first, dir.store()).unwrap();
        // Check the lock directly: bind by itself would reject the socket too.
        assert_eq!(
            lock_endpoint(path.parent().unwrap(), uid).unwrap_err().kind(),
            io::ErrorKind::AddrInUse,
        );
        assert_eq!(
            Endpoint::bind(path.clone(), uid).err().unwrap().kind(),
            io::ErrorKind::AddrInUse,
        );
        let mut stream = UnixStream::connect(&path).unwrap();
        stream.set_read_timeout(Some(REQUEST_TIMEOUT)).unwrap();
        stream.write_all(b"{\"v\":1,\"op\":\"ping\"}\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&response).unwrap()["data"]["pong"], true);
        server.shutdown();
        assert!(!path.exists());
        drop(Endpoint::bind(path.clone(), uid).unwrap());
        assert!(!path.exists());
    }

    #[test]
    fn preserves_replaced_and_preexisting_socket_entries() {
        let dir = TestDir::new();
        let path = dir.endpoint_path();
        let uid = effective_uid(&dir.0).unwrap();
        let endpoint = Endpoint::bind(path.clone(), uid).unwrap();
        let moved = path.with_file_name("moved.sock");
        fs::rename(&path, &moved).unwrap();
        let replacement = UnixListener::bind(&path).unwrap();
        drop(endpoint);
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
        drop(replacement); // A stale socket also blocks startup.
        assert!(Endpoint::bind(path.clone(), uid).is_err());
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"unrelated").unwrap();
        assert!(Endpoint::bind(path.clone(), uid).is_err());
        assert_eq!(fs::read(path).unwrap(), b"unrelated");
    }

    #[test]
    fn list_budget_counts_envelope_and_newline() {
        let dir = TestDir::new();
        let store = dir.store();
        let mut cache = Cache::open(store.path()).unwrap();
        let make_thread = |id: &str| -> Thread { serde_json::from_value(json!({
            "id": id, "subreddit": "budget", "title": "", "body": "",
            "captured_at": 0, "comments": [], "missing": [],
            "media_urls": vec!["u".to_owned(); 8],
        })).unwrap() };
        let mut threads = Vec::new();
        for index in 0..16 {
            let thread = make_thread(&format!("t3_budget{index}"));
            cache.import(&thread, 1024 * 1024).unwrap();
            cache.save_item(&thread.id, "post", "Budget", false).unwrap();
            threads.push(thread);
        }
        let request = json!({"v": 1, "op": "library_list"});
        let initial = handle(&request, &store, deadline());
        assert_eq!(initial["data"].as_array().unwrap().len(), threads.len());
        let base = encode_response(&initial).unwrap().len();
        let extra = MAX_LINE - base;
        let slots = threads.len() * 8;
        assert!(extra <= slots * 511);
        for (index, thread) in threads.iter_mut().enumerate() {
            thread.media_urls = (0..8)
                .map(|slot| {
                    let item = index * 8 + slot;
                    "u".repeat(1 + extra / slots + usize::from(item < extra % slots))
                })
                .collect();
            cache.import(thread, 1024 * 1024).unwrap();
        }
        let exact = handle(&request, &store, deadline());
        assert_eq!(exact["data"].as_array().unwrap().len(), 16);
        assert_eq!(encode_response(&exact).unwrap().len(), MAX_LINE);
        threads[0].title.push('a');
        cache.import(&threads[0], 1024 * 1024).unwrap();
        let oversized = handle(&request, &store, deadline());
        assert_eq!(oversized["ok"], true);
        assert_eq!(oversized["data"].as_array().unwrap().len(), 15);
    }
}

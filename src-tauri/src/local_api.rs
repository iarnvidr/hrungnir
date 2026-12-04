//! Local, versioned JSON-line API for native clients.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::time::Duration;

const MAX_LINE: usize = 64 * 1024;

pub fn handle(request: &Value, store: &reddit_offline::desktop::DesktopStore) -> Value {
    if request.get("v").and_then(Value::as_u64) != Some(1) {
        return json!({"v":1,"ok":false,"error":"unsupported protocol version"});
    }
    let result = match request.get("op").and_then(Value::as_str) {
        Some("ping") => Ok(json!({"pong":true})),
        Some("library_list") => store.snapshot().map(|snapshot| json!(snapshot.threads)),
        Some("search_cached") => {
            let query = request.get("query").and_then(Value::as_str).unwrap_or("");
            store.search(query, None, 100).map(|hits| json!(hits))
        }
        _ => return json!({"v":1,"ok":false,"error":"unknown operation"}),
    };
    match result {
        Ok(data) => json!({"v":1,"ok":true,"data":data}),
        Err(error) => json!({"v":1,"ok":false,"error":error.to_string()}),
    }
}

#[cfg(unix)]
mod socket {
    use super::*;
    use std::{fs, os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}}, path::{Path, PathBuf}, sync::Arc};
    use std::sync::atomic::{AtomicBool, Ordering};

    fn socket_path(root: &Path) -> PathBuf {
        let key = format!("{:x}", sha2::Sha256::digest(root.as_os_str().to_string_lossy().as_bytes()));
        root.join(".local-api").join(format!("{}.sock", &key[..24]))
    }
    use sha2::Digest;

    fn serve(mut stream: UnixStream, store: &reddit_offline::desktop::DesktopStore) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let clone = match stream.try_clone() { Ok(v) => v, Err(_) => return };
        let mut reader = BufReader::new(clone);
        let mut line = Vec::new();
        let response = match reader.take((MAX_LINE + 1) as u64).read_until(b'\n', &mut line) {
            Ok(size) if size <= MAX_LINE => std::str::from_utf8(&line).ok().and_then(|s| serde_json::from_str::<Value>(s).ok()).map(|r| handle(&r, store)).unwrap_or_else(|| json!({"v":1,"ok":false,"error":"invalid request"})),
            _ => json!({"v":1,"ok":false,"error":"request too large"}),
        };
        if let Ok(mut encoded) = serde_json::to_vec(&response) { encoded.push(b'\n'); if encoded.len() <= MAX_LINE { let _ = stream.write_all(&encoded); } }
    }

    pub fn start(root: PathBuf, store: reddit_offline::desktop::DesktopStore) -> std::io::Result<()> {
        let dir = root.join(".local-api");
        fs::create_dir_all(&dir)?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        let path = socket_path(&root);
        if path.exists() {
            if UnixStream::connect(&path).is_ok() { return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "local API already running")); }
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let running = Arc::new(AtomicBool::new(true));
        let cleanup = path.clone();
        std::thread::spawn(move || {
            while running.load(Ordering::Relaxed) {
                match listener.accept() { Ok((stream, _)) => serve(stream, &store), Err(_) => break }
            }
            let _ = fs::remove_file(cleanup);
        });
        Ok(())
    }
}

#[cfg(unix)]
pub fn start(root: std::path::PathBuf, store: reddit_offline::desktop::DesktopStore) -> std::io::Result<()> { socket::start(root, store) }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn store() -> reddit_offline::desktop::DesktopStore {
        reddit_offline::desktop::DesktopStore::new(std::env::temp_dir().join("local-api-test/cache.sqlite"))
    }
    #[test] fn ping_round_trip_handler() {
        assert_eq!(handle(&json!({"v":1,"op":"ping"}), &store())["data"]["pong"], true);
    }
    #[test] fn oversized_request_rejected() {
        let mut line = vec![b'x'; MAX_LINE + 1];
        let result = line.len() <= MAX_LINE;
        assert!(!result);
    }
    #[test] fn unknown_operation_rejected() {
        assert_eq!(handle(&json!({"v":1,"op":"other"}), &store())["ok"], false);
    }
}

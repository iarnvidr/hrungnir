//! Local, versioned JSON-line API for native clients.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::time::Duration;
const MAX_LINE: usize = 64 * 1024;

impl reddit_offline::desktop::DesktopStore {
    fn library_list(&self, limit: usize) -> reddit_offline::Result<Vec<Value>> {
        let db = rusqlite::Connection::open_with_flags(self.path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut stmt = db.prepare("SELECT t.payload,s.id,s.kind,s.collection,s.keep_forever,s.saved_at FROM saved_items s JOIN threads t ON t.id=s.id ORDER BY s.saved_at DESC LIMIT ?1")?;
        let rows = stmt.query_map([limit.min(500) as i64], |r| {
            let payload: String = r.get(0)?;
            let thread: Value = serde_json::from_str(&payload).map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))?;
            Ok(json!({"thread":thread,"saved":{"id":r.get::<_,String>(1)?,"kind":r.get::<_,String>(2)?,"collection":r.get::<_,String>(3)?,"keep_forever":r.get::<_,bool>(4)?,"saved_at":r.get::<_,i64>(5)?}}))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }
}

pub fn handle(request: &Value, store: &reddit_offline::desktop::DesktopStore) -> Value {
    if request.get("v").and_then(Value::as_u64) != Some(1) { return json!({"v":1,"ok":false,"error":"unsupported protocol version"}); }
    let result = match request.get("op").and_then(Value::as_str) {
        Some("ping") => Ok(json!({"pong":true})),
        Some("library_list") => store.library_list(request.get("limit").and_then(Value::as_u64).unwrap_or(100).min(500) as usize).map(|items| json!(items)),
        Some("search_cached") => { let query = request.get("query").and_then(Value::as_str).unwrap_or(""); store.search(query, None, 100).map(|hits| json!(hits)) }
        _ => return json!({"v":1,"ok":false,"error":"unknown operation"}),
    };
    match result { Ok(data) => json!({"v":1,"ok":true,"data":data}), Err(_) => json!({"v":1,"ok":false,"error":"backend unavailable"}) }
}

#[cfg(unix)]
mod socket {
    use super::*;
    use std::{fs, os::unix::{fs::{MetadataExt, PermissionsExt, FileTypeExt}, net::{UnixListener, UnixStream}}, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicUsize, Ordering}}};
    use sha2::Digest;
    fn socket_path(root: &Path) -> PathBuf {
        let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let key = format!("{:x}", sha2::Sha256::digest(canonical.as_os_str().as_encoded_bytes()));
        PathBuf::from(format!("/tmp/hrungnir-{}/{}.sock", unsafe { libc::geteuid() }, &key[..24]))
    }
    fn serve(mut stream: UnixStream, store: &reddit_offline::desktop::DesktopStore) {
        if stream.set_read_timeout(Some(Duration::from_secs(5))).is_err() || stream.set_write_timeout(Some(Duration::from_secs(5))).is_err() { return; }
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let clone = match stream.try_clone() { Ok(v) => v, Err(_) => return };
        let mut reader = BufReader::new(clone); let mut line = Vec::new();
        let response = match reader.take((MAX_LINE + 1) as u64).read_until(b'\n', &mut line) {
            Ok(size) if size <= MAX_LINE && line.last() == Some(&b'\n') && std::time::Instant::now() < deadline => std::str::from_utf8(&line).ok().and_then(|s| serde_json::from_str::<Value>(s).ok()).map(|r| handle(&r, store)).unwrap_or_else(|| json!({"v":1,"ok":false,"error":"invalid request"})),
            Ok(size) if size > MAX_LINE => json!({"v":1,"ok":false,"error":"request too large"}),
            _ => json!({"v":1,"ok":false,"error":"incomplete request"}),
        };
        if let Ok(mut encoded) = serde_json::to_vec(&response) { encoded.push(b'\n'); if encoded.len() > MAX_LINE { encoded = b"{\"v\":1,\"ok\":false,\"error\":\"response too large\"}\n".to_vec(); } let _ = stream.write_all(&encoded); }
    }
    pub fn start(root: PathBuf, store: reddit_offline::desktop::DesktopStore) -> std::io::Result<()> {
        let path = socket_path(&root); let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let metadata = fs::symlink_metadata(dir)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() || metadata.uid() != unsafe { libc::geteuid() } { return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "unsafe local API directory")); }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        if fs::symlink_metadata(dir)?.mode() & 0o777 != 0o700 { return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "unsafe local API permissions")); }
        if let Ok(entry) = fs::symlink_metadata(&path) {
            if !entry.file_type().is_socket() || entry.uid() != unsafe { libc::geteuid() } { return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "local API entry is in use")); }
            match UnixStream::connect(&path) { Ok(_) => return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "local API already running")), Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => fs::remove_file(&path)?, Err(e) => return Err(e) }
        }
        let listener = UnixListener::bind(&path)?; fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let active = Arc::new(AtomicUsize::new(0)); let cleanup = path.clone();
        std::thread::spawn(move || loop { match listener.accept() {
            Ok((stream,_)) => { let previous = active.fetch_add(1, Ordering::SeqCst); if previous >= 4 { active.fetch_sub(1, Ordering::SeqCst); drop(stream); continue; } let active=active.clone(); let store=store.clone(); std::thread::spawn(move || { serve(stream,&store); active.fetch_sub(1,Ordering::SeqCst); }); },
            Err(_) => break
        }});
        let _ = cleanup; Ok(())
    }
}
#[cfg(unix)]
pub fn start(root: std::path::PathBuf, store: reddit_offline::desktop::DesktopStore) -> std::io::Result<()> { socket::start(root, store) }

#[cfg(test)]
mod tests {
 use super::*; use serde_json::json;
 fn store() -> reddit_offline::desktop::DesktopStore { reddit_offline::desktop::DesktopStore::new(std::env::temp_dir().join("local-api-test/cache.sqlite")) }
 #[test] fn ping_round_trip_handler() { assert_eq!(handle(&json!({"v":1,"op":"ping"}), &store())["data"]["pong"], true); }
 #[test] fn oversized_request_rejected() { let mut pair=std::os::unix::net::UnixStream::pair().unwrap(); use std::io::Write; pair.0.write_all(&vec![b'x';MAX_LINE+1]).unwrap(); let mut line=Vec::new(); let size=BufReader::new(pair.1).take((MAX_LINE+1) as u64).read_until(b'\n',&mut line).unwrap(); assert!(size>MAX_LINE); }
 #[test] fn unknown_operation_rejected() { assert_eq!(handle(&json!({"v":1,"op":"other"}), &store())["ok"], false); }
}

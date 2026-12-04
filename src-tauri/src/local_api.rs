//! Local, versioned JSON-line API for native clients.
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::time::Duration;
const MAX_LINE: usize = 64 * 1024;

pub fn handle(request: &Value, store: &reddit_offline::desktop::DesktopStore) -> Value {
    if request.get("v").and_then(Value::as_u64) != Some(1) { return json!({"v":1,"ok":false,"error":"unsupported protocol version"}); }
    let result = match request.get("op").and_then(Value::as_str) {
        Some("ping") => Ok(json!({"pong":true})),
        Some("library_list") => store.library_list(request.get("limit").and_then(Value::as_u64).unwrap_or(100).min(500) as usize).map(|items| json!(items)),
        Some("search_cached") => { let query = request.get("query").and_then(Value::as_str).unwrap_or(""); store.search_read_only(query, 100).map(|hits| json!(hits)) }
        _ => return json!({"v":1,"ok":false,"error":"unknown operation"}),
    };
    match result { Ok(data) => json!({"v":1,"ok":true,"data":data}), Err(_) => json!({"v":1,"ok":false,"error":"backend unavailable"}) }
}

#[cfg(unix)]
mod socket {
    use super::*;
    use std::{fs, os::unix::{fs::{MetadataExt, PermissionsExt, FileTypeExt, DirBuilderExt}, net::{UnixListener, UnixStream}}, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicUsize, Ordering}}};
    use sha2::Digest;
    fn socket_path(root: &Path) -> std::io::Result<PathBuf> {
        let canonical = root.canonicalize()?;
        let key = format!("{:x}", sha2::Sha256::digest(canonical.as_os_str().as_encoded_bytes()));
        // The data root is created and owned by this process, so its uid identifies our user without libc.
        let uid = fs::metadata(root)?.uid();
        Ok(PathBuf::from(format!("/tmp/hrungnir-{}/{}.sock", uid, &key[..24])))
    }
    fn serve(mut stream: UnixStream, store: &reddit_offline::desktop::DesktopStore) {
        if stream.set_read_timeout(Some(Duration::from_secs(5))).is_err() || stream.set_write_timeout(Some(Duration::from_secs(5))).is_err() { return; }
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut line = Vec::new();
        let response = loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() { break json!({"v":1,"ok":false,"error":"incomplete request"}); }
            if stream.set_read_timeout(Some(remaining)).is_err() { return; }
            let mut byte = [0u8; 1];
            match stream.read(&mut byte) {
                Ok(0) => break json!({"v":1,"ok":false,"error":"incomplete request"}),
                Ok(_) if byte[0] == b'\n' => break std::str::from_utf8(&line).ok().and_then(|s| serde_json::from_str::<Value>(s).ok()).map(|r| handle(&r, store)).unwrap_or_else(|| json!({"v":1,"ok":false,"error":"invalid request"})),
                Ok(_) if line.len() >= MAX_LINE => break json!({"v":1,"ok":false,"error":"request too large"}),
                Ok(_) => line.push(byte[0]),
                Err(_) => break json!({"v":1,"ok":false,"error":"incomplete request"}),
            }
        };
        if let Ok(mut encoded) = serde_json::to_vec(&response) { encoded.push(b'\n'); if encoded.len() > MAX_LINE { encoded = b"{\"v\":1,\"ok\":false,\"error\":\"response too large\"}\n".to_vec(); } let deadline = std::time::Instant::now() + Duration::from_secs(5); let mut written=0; while written < encoded.len() { let remaining=deadline.saturating_duration_since(std::time::Instant::now()); if remaining.is_zero() || stream.set_write_timeout(Some(remaining)).is_err() { break; } match stream.write(&encoded[written..]) { Ok(0) | Err(_) => break, Ok(n) => written+=n } } }
    }
    pub fn start(root: PathBuf, store: reddit_offline::desktop::DesktopStore) -> std::io::Result<()> {
        let path = socket_path(&root)?; let dir = path.parent().unwrap();
        match fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {},
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {},
            Err(e) => return Err(e),
        }
        let metadata = fs::symlink_metadata(dir)?;
        // Compare against the app-owned data root, rather than relying on libc's effective-uid API.
        let owner_uid = fs::metadata(&root)?.uid();
        if metadata.file_type().is_symlink() || !metadata.is_dir() || metadata.uid() != owner_uid { return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "unsafe local API directory")); }
        if fs::symlink_metadata(dir)?.mode() & 0o777 != 0o700 { return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "unsafe local API permissions")); }
        if let Ok(entry) = fs::symlink_metadata(&path) {
            if !entry.file_type().is_socket() || entry.uid() != owner_uid { return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "local API entry is in use")); }
            return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "local API entry exists; refusing to remove it"));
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
 #[cfg(unix)] #[test] fn socket_path_uses_data_root_owner_uid() { use std::os::unix::fs::MetadataExt; let root=std::env::temp_dir(); let path=socket::socket_path(&root).unwrap(); assert!(path.starts_with(format!("/tmp/hrungnir-{}", std::fs::metadata(root).unwrap().uid()))); }
 #[test] fn oversized_request_rejected() { let (mut client, server)=std::os::unix::net::UnixStream::pair().unwrap(); let store=store(); let worker=std::thread::spawn(move || socket::serve(server,&store)); client.write_all(&vec![b'x';MAX_LINE+1]).unwrap(); client.shutdown(std::net::Shutdown::Write).unwrap(); let mut response=String::new(); client.read_to_string(&mut response).unwrap(); worker.join().unwrap(); assert!(response.contains("request too large")); }
 #[test] fn unknown_operation_rejected() { assert_eq!(handle(&json!({"v":1,"op":"other"}), &store())["ok"], false); }
}

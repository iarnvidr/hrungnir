//! Opt-in HTTP preview on IPv4 loopback. Unlike the native socket API, it
//! needs no endpoint files: the bootstrap credential and sessions live in RAM.
use reddit_offline::desktop::DesktopStore;
use std::borrow::Cow;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CONNECTIONS: usize = 8;
const BOOTSTRAP_TTL: Duration = Duration::from_secs(5 * 60);
const SESSION_SECONDS: u64 = 3600;
const MAX_SESSIONS: usize = 4;
// Match the native local API's row cap and JSON array budget (its 64 KiB
// limit includes an envelope and newline; ours returns just the array).
const LIST_LIMIT: usize = 500;
const LIST_ARRAY_BUDGET: usize = 64 * 1024 - (b"{\"v\":1,\"ok\":true,\"data\":[]}\n".len() - 2);
const PAGE: &str = include_str!("../../reader/pwa/index.html");
const SCRIPT: &str = include_str!("../../reader/pwa/app.js");
const COOKIE: &str = "hrungnir_session";
const BAD_REQUEST: &str = "400 Bad Request";
const UNAUTHORIZED: &str = "401 Unauthorized";
const FORBIDDEN: &str = "403 Forbidden";
const NOT_FOUND: &str = "404 Not Found";
const METHOD_NOT_ALLOWED: &str = "405 Method Not Allowed";
const HEAD_TOO_LARGE: &str = "431 Request Header Fields Too Large";
const UNAVAILABLE: &str = "503 Service Unavailable";

#[derive(Clone, Copy)]
struct Secret([u8; 64]);

impl Secret {
    fn generate() -> io::Result<Self> {
        let mut bytes = [0; 32];
        File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        let hex = b"0123456789abcdef";
        let mut secret = [0; 64];
        for (byte, pair) in bytes.into_iter().zip(secret.chunks_exact_mut(2)) {
            pair[0] = hex[usize::from(byte >> 4)];
            pair[1] = hex[usize::from(byte & 0x0f)];
        }
        Ok(Self(secret))
    }

    fn as_str(&self) -> &str {
        // Constructed exclusively from ASCII hex digits.
        std::str::from_utf8(&self.0).unwrap()
    }

    fn matches(&self, candidate: &str) -> bool {
        // Length is public. For fixed-length input, process all bytes without
        // early exit; black_box inhibits folding this into a short-circuit compare.
        if candidate.len() != self.0.len() {
            return false;
        }
        let mut diff = 0;
        for (&expected, &actual) in self.0.iter().zip(candidate.as_bytes()) {
            diff = std::hint::black_box(diff | (expected ^ actual));
        }
        diff == 0
    }
}

struct Credential {
    secret: Secret,
    expires: Instant,
}

struct Auth {
    bootstrap: Option<Credential>,
    sessions: Vec<Credential>,
}

impl Auth {
    fn redeem(&mut self, candidate: &str, now: Instant) -> Result<Secret, &'static str> {
        if !self
            .bootstrap
            .as_ref()
            .is_some_and(|token| token.expires > now && token.secret.matches(candidate))
        {
            return Err(UNAUTHORIZED);
        }
        self.sessions.retain(|session| session.expires > now);
        if self.sessions.len() >= MAX_SESSIONS {
            return Err(UNAVAILABLE);
        }
        let secret = Secret::generate().map_err(|_| UNAVAILABLE)?;
        self.bootstrap = None;
        self.sessions.push(Credential {
            secret,
            expires: now + Duration::from_secs(SESSION_SECONDS),
        });
        Ok(secret)
    }

    fn authenticated(&mut self, cookie: Option<&str>, now: Instant) -> bool {
        self.sessions.retain(|session| session.expires > now);
        let Some(cookie) = cookie else {
            return false;
        };
        let mut pairs = cookie.split(';').filter_map(|pair| {
            let (name, value) = pair.trim_matches([' ', '\t']).split_once('=')?;
            (name == COOKIE).then_some(value)
        });
        let Some(id) = pairs.next() else {
            return false;
        };
        pairs.next().is_none() && self.sessions.iter().any(|session| session.secret.matches(id))
    }
}

struct Preview {
    ip_host: String,
    localhost_host: String,
    store: DesktopStore,
    auth: Mutex<Auth>,
}

struct Request<'a> {
    method: &'a str,
    target: &'a str,
    host: &'a str,
    origin: Option<&'a str>,
    cookie: Option<&'a str>,
    has_body: bool,
}

fn http_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

impl<'a> Request<'a> {
    fn parse(head: &'a str) -> Result<Self, &'static str> {
        let mut lines = head.split("\r\n");
        let mut request_line = lines.next().ok_or(BAD_REQUEST)?.split(' ');
        let method = request_line
            .next()
            .filter(|s| http_token(s))
            .ok_or(BAD_REQUEST)?;
        let target = request_line
            .next()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic() && b != b'#'))
            .ok_or(BAD_REQUEST)?;
        if request_line.next() != Some("HTTP/1.1") || request_line.next().is_some() {
            return Err(BAD_REQUEST);
        }

        let (mut host, mut origin, mut cookie, mut length) = (None, None, None, None);
        let mut transfer_encoding = false;
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(BAD_REQUEST)?;
            if !http_token(name) || !value.bytes().all(|b| b == b'\t' || (b >= b' ' && b != 0x7f)) {
                return Err(BAD_REQUEST);
            }
            let value = value.trim_matches([' ', '\t']);
            let (field, duplicate) = if name.eq_ignore_ascii_case("Host") {
                (&mut host, FORBIDDEN)
            } else if name.eq_ignore_ascii_case("Origin") {
                (&mut origin, FORBIDDEN)
            } else if name.eq_ignore_ascii_case("Cookie") {
                (&mut cookie, BAD_REQUEST)
            } else if name.eq_ignore_ascii_case("Content-Length") {
                (&mut length, BAD_REQUEST)
            } else {
                transfer_encoding |= name.eq_ignore_ascii_case("Transfer-Encoding");
                continue;
            };
            if field.replace(value).is_some() {
                return Err(duplicate);
            }
        }
        Ok(Self {
            method,
            target,
            host: host.ok_or(FORBIDDEN)?,
            origin,
            cookie,
            has_body: transfer_encoding || length.is_some_and(|value| value != "0"),
        })
    }
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    let time = deadline.saturating_duration_since(Instant::now());
    if time.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(time)
}

fn read_head<'a>(
    stream: &mut TcpStream,
    buf: &'a mut [u8; MAX_HEAD],
    deadline: Instant,
) -> Result<&'a str, &'static str> {
    let mut used: usize = 0;
    while used < buf.len() {
        let time = remaining(deadline).map_err(|_| BAD_REQUEST)?;
        stream.set_read_timeout(Some(time)).map_err(|_| BAD_REQUEST)?;
        let count = match stream.read(&mut buf[used..]) {
            Ok(0) => return Err(BAD_REQUEST),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(BAD_REQUEST),
        };
        // A delimiter can start at most three bytes before this read.
        let start = used.saturating_sub(3);
        used += count;
        if let Some(end) = buf[start..used].windows(4).position(|w| w == b"\r\n\r\n") {
            return std::str::from_utf8(&buf[..start + end]).map_err(|_| BAD_REQUEST);
        }
    }
    Err(HEAD_TOO_LARGE)
}

enum Response {
    Redirect(Secret),
    Page,
    Script,
    Library(Vec<u8>),
}

impl Preview {
    fn route(&self, request: Request<'_>, deadline: Instant) -> Result<Response, &'static str> {
        if request.host != self.ip_host.as_str() && request.host != self.localhost_host.as_str() {
            return Err(FORBIDDEN);
        }
        if request
            .origin
            .is_some_and(|origin| origin.strip_prefix("http://") != Some(request.host))
        {
            return Err(FORBIDDEN);
        }
        if request.method != "GET" {
            return Err(METHOD_NOT_ALLOWED);
        }
        if !request.target.starts_with('/') || request.has_body {
            return Err(BAD_REQUEST);
        }
        {
            let mut auth = self.auth.lock().map_err(|_| UNAVAILABLE)?;
            remaining(deadline).map_err(|_| UNAVAILABLE)?;
            let now = Instant::now();
            if auth.bootstrap.as_ref().is_some_and(|token| token.expires <= now) {
                auth.bootstrap = None;
            }
            if let Some(token) = request.target.strip_prefix("/?t=") {
                return auth.redeem(token, now).map(Response::Redirect);
            }
            if !auth.authenticated(request.cookie, now) {
                return Err(UNAUTHORIZED);
            }
        }
        match request.target {
            "/" => Ok(Response::Page),
            "/app.js" => Ok(Response::Script),
            "/api/library" => {
                let items = self
                    .store
                    .library_list(LIST_LIMIT, LIST_ARRAY_BUDGET, deadline)
                    .map_err(|_| UNAVAILABLE)?;
                let body = serde_json::to_vec(&items).map_err(|_| UNAVAILABLE)?;
                if body.len() > LIST_ARRAY_BUDGET {
                    return Err(UNAVAILABLE);
                }
                Ok(Response::Library(body))
            }
            _ => Err(NOT_FOUND),
        }
    }
}

fn serve(mut stream: TcpStream, preview: &Preview, deadline: Instant) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    let mut buf = [0; MAX_HEAD];
    let response = read_head(&mut stream, &mut buf, deadline)
        .and_then(Request::parse)
        .and_then(|request| preview.route(request, deadline));
    let (status, extra, body): (&str, Cow<'_, str>, &[u8]) = match &response {
        Ok(Response::Redirect(id)) => (
            "303 See Other",
            Cow::Owned(format!(
                "Location: /\r\nSet-Cookie: {COOKIE}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age={SESSION_SECONDS}\r\n",
                id.as_str()
            )),
            b"",
        ),
        Ok(Response::Page) => (
            "200 OK",
            "Content-Type: text/html; charset=utf-8\r\n".into(),
            PAGE.as_bytes(),
        ),
        Ok(Response::Script) => (
            "200 OK",
            "Content-Type: text/javascript; charset=utf-8\r\n".into(),
            SCRIPT.as_bytes(),
        ),
        Ok(Response::Library(body)) => (
            "200 OK",
            "Content-Type: application/json\r\n".into(),
            body.as_slice(),
        ),
        Err(status) if *status == METHOD_NOT_ALLOWED => (*status, "Allow: GET\r\n".into(), b""),
        Err(status) => (*status, "".into(), b""),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\n\
         Connection: close\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'\r\n\
         Referrer-Policy: no-referrer\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\n\
         {extra}\r\n",
        body.len(),
    );
    for mut pending in [head.as_bytes(), body] {
        while !pending.is_empty() {
            stream.set_write_timeout(Some(remaining(deadline)?))?;
            match stream.write(pending) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => pending = &pending[count..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

struct WorkerSlot(Arc<AtomicUsize>);

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn listen(listener: TcpListener, preview: Arc<Preview>, stop: &AtomicBool) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                let deadline = Instant::now() + REQUEST_TIMEOUT;
                // Only this listener can increment the count. Excess connections
                // are closed without spawning or waiting on their request data.
                if active.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
                    continue;
                }
                active.fetch_add(1, Ordering::Relaxed);
                let slot = WorkerSlot(Arc::clone(&active));
                let preview = Arc::clone(&preview);
                let _ = thread::Builder::new().spawn(move || {
                    let _slot = slot;
                    let _ = serve(stream, &preview, deadline);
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
    fn launch(store: DesktopStore, token: Secret) -> io::Result<(Self, u16)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let preview = Arc::new(Preview {
            ip_host: format!("127.0.0.1:{port}"),
            localhost_host: format!("localhost:{port}"),
            store,
            auth: Mutex::new(Auth {
                bootstrap: Some(Credential {
                    secret: token,
                    expires: Instant::now() + BOOTSTRAP_TTL,
                }),
                sessions: Vec::new(),
            }),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let listener = thread::Builder::new().spawn(move || listen(listener, preview, &flag))?;
        Ok((
            Self {
                stop,
                listener: Mutex::new(Some(listener)),
            },
            port,
        ))
    }

    pub(super) fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        let mut listener = self.listener.lock().unwrap_or_else(|error| error.into_inner());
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

pub(super) fn start(store: DesktopStore) -> io::Result<Server> {
    let token = Secret::generate()?;
    let (server, port) = Server::launch(store, token)?;
    let url = format!("http://127.0.0.1:{port}/?t={}", token.as_str());
    // This is the only announcement. Do not send it through diagnostics.
    let _ = writeln!(io::stdout().lock(), "Browser preview: {url}");
    #[cfg(target_os = "macos")]
    let _ = thread::Builder::new().spawn(move || {
        use std::process::{Command, Stdio};
        let _ = Command::new("/usr/bin/open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
    Ok(server)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reddit_offline::{Cache, Thread};
    use serde_json::{json, Value};
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::path::PathBuf;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            loop {
                let counter = NEXT.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir()
                    .join(format!("hrungnir-preview-test-{}-{counter}", std::process::id()));
                match builder.create(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("could not create fixture directory: {error}"),
                }
            }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct Reply {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Reply {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers.iter().find_map(|(key, value)| {
                key.eq_ignore_ascii_case(name).then_some(value.as_str())
            })
        }
    }

    fn exchange(port: u16, request: &str) -> Reply {
        let address = (Ipv4Addr::LOCALHOST, port).into();
        let mut stream = TcpStream::connect_timeout(&address, REQUEST_TIMEOUT).unwrap();
        stream.set_read_timeout(Some(REQUEST_TIMEOUT)).unwrap();
        stream.set_write_timeout(Some(REQUEST_TIMEOUT)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).unwrap();
        assert!(line.starts_with("HTTP/1.1 "));
        let status = line.split(' ').nth(1).unwrap().parse().unwrap();
        let mut reply = Reply {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        };
        loop {
            line.clear();
            assert_ne!(stream.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            let (key, value) = line.trim_end_matches("\r\n").split_once(':').unwrap();
            reply.headers.push((key.to_owned(), value.trim().to_owned()));
        }
        assert_eq!(reply.header("Connection"), Some("close"));
        assert_eq!(reply.header("Cache-Control"), Some("no-store"));
        assert_eq!(reply.header("X-Content-Type-Options"), Some("nosniff"));
        assert_eq!(reply.header("Referrer-Policy"), Some("no-referrer"));
        assert_eq!(
            reply.header("Cross-Origin-Resource-Policy"),
            Some("same-origin")
        );
        let csp = reply.header("Content-Security-Policy").unwrap();
        assert!(csp.starts_with("default-src 'none'; script-src 'self';"));
        assert!(!csp.contains("'unsafe-inline'"));
        assert!(!reply.headers.iter().any(|(name, _)| {
            name.to_ascii_lowercase().starts_with("access-control-")
        }));
        let length: usize = reply.header("Content-Length").unwrap().parse().unwrap();
        reply.body.resize(length, 0);
        // Read exactly the framed body. An oversized request can leave bytes on
        // the TCP socket, so closing the server may reset rather than send EOF.
        stream.read_exact(&mut reply.body).unwrap();
        reply
    }

    #[test]
    fn browser_library_requires_desktop_session() {
        let dir = TestDir::new();
        let store = DesktopStore::new(dir.0.join("cache.sqlite"));
        let mut cache = Cache::open(store.path()).unwrap();
        for id in ["t3_saved", "t3_unsaved"] {
            let thread: Thread = serde_json::from_value(json!({
                "id": id, "subreddit": "test", "title": "Saved <title>", "body": "",
                "captured_at": 0, "comments": [], "missing": [], "comment_count": 12,
            }))
            .unwrap();
            cache.import(&thread, 1024 * 1024).unwrap();
        }
        cache.save_item("t3_saved", "post", "Test", true).unwrap();
        drop(cache);

        let token = Secret::generate().unwrap();
        // Launch without printing a URL or invoking the system browser.
        let (_server, port) = Server::launch(store, token).unwrap();
        let host = format!("127.0.0.1:{port}");
        let get = |target: &str, headers: &str| {
            exchange(
                port,
                &format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n{headers}\r\n"),
            )
        };

        for target in ["/api/library", "/", "/app.js"] {
            let reply = get(target, "");
            assert_eq!(reply.status, 401);
            assert!(reply.body.is_empty());
            assert!(reply.header("Set-Cookie").is_none());
        }
        assert_eq!(get("/?t=wrong", "").status, 401);
        let bootstrap = format!("/?t={}", token.as_str());
        let reply = get(bootstrap.as_str(), "");
        assert_eq!(reply.status, 303);
        assert!(reply.header("Location") == Some("/"));
        assert!(reply.body.is_empty());
        let (cookie, attrs) = reply.header("Set-Cookie").unwrap().split_once(';').unwrap();
        assert!(attrs == " HttpOnly; SameSite=Strict; Path=/; Max-Age=3600");
        let id = cookie.strip_prefix("hrungnir_session=").unwrap();
        assert!(id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(!token.matches(id));
        let cookie = format!("Cookie: {cookie}\r\n");

        let reply = get("/api/library", cookie.as_str());
        assert_eq!(reply.status, 200);
        assert_eq!(reply.header("Content-Type"), Some("application/json"));
        let data: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(data.as_array().unwrap().len(), 1);
        assert_eq!(data[0]["id"], "t3_saved");
        assert_eq!(data[0]["thread"]["title"], "Saved <title>");
        assert_eq!(data[0]["thread"]["subreddit"], "test");
        assert_eq!(data[0]["thread"]["comment_count"], 12);
        assert_eq!(data[0]["collection"], "Test");
        let reply = get("/", cookie.as_str());
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body.as_slice(), PAGE.as_bytes());
        let reply = get("/app.js", cookie.as_str());
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body.as_slice(), SCRIPT.as_bytes());
        assert_eq!(get("/other", cookie.as_str()).status, 404);

        let replay = get(bootstrap.as_str(), cookie.as_str());
        assert!(matches!(replay.status, 401 | 404));
        assert!(replay.body.is_empty());
        assert!(replay.header("Set-Cookie").is_none());
        let wrong_host = exchange(
            port,
            &format!("GET /api/library HTTP/1.1\r\nHost: wrong.example:{port}\r\n{cookie}\r\n"),
        );
        assert_eq!(wrong_host.status, 403);
        assert!(wrong_host.body.is_empty());
        assert_eq!(
            get("/api/library", &format!("Host: {host}\r\n{cookie}")).status,
            403
        );
        let wrong_origin = get(
            "/api/library",
            &format!("Origin: https://wrong.example\r\n{cookie}"),
        );
        assert_eq!(wrong_origin.status, 403);
        assert!(wrong_origin.body.is_empty());
        let same_origin = exchange(
            port,
            &format!(
                "GET /api/library HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: http://localhost:{port}\r\n{cookie}\r\n"
            ),
        );
        assert_eq!(same_origin.status, 200);
        let post = exchange(
            port,
            &format!("POST /api/library HTTP/1.1\r\nHost: {host}\r\n{cookie}\r\n"),
        );
        assert_eq!(post.status, 405);
        assert_eq!(post.header("Allow"), Some("GET"));

        // An exactly full head is accepted; one extra byte is not.
        let prefix = format!("GET /api/library HTTP/1.1\r\nHost: {host}\r\n{cookie}X-Pad: ");
        let padding = MAX_HEAD - prefix.len() - 4;
        assert_eq!(
            exchange(port, &format!("{prefix}{}\r\n\r\n", "x".repeat(padding))).status,
            200
        );
        let oversized = exchange(
            port,
            &format!("{prefix}{}\r\n\r\n", "x".repeat(padding + 1)),
        );
        assert!(matches!(oversized.status, 431 | 400));
        assert!(oversized.body.is_empty());
    }

    #[test]
    fn browser_preview_script_does_not_use_inner_html() {
        assert!(SCRIPT.contains("textContent"));
        assert!(!SCRIPT.to_ascii_lowercase().contains("innerhtml"));
    }

    #[test]
    fn browser_credentials_have_fixed_expiry() {
        let now = Instant::now();
        let token = Secret::generate().unwrap();
        let expires = now + BOOTSTRAP_TTL;
        let mut auth = Auth {
            bootstrap: Some(Credential {
                secret: token,
                expires,
            }),
            sessions: Vec::new(),
        };
        assert!(matches!(
            auth.redeem(token.as_str(), expires),
            Err(UNAUTHORIZED)
        ));
        let issued = expires - Duration::from_secs(1);
        let id = auth.redeem(token.as_str(), issued).unwrap();
        let cookie = format!("{COOKIE}={}", id.as_str());
        let end = issued + Duration::from_secs(SESSION_SECONDS);
        assert!(auth.authenticated(Some(&cookie), end - Duration::from_secs(1)));
        assert!(!auth.authenticated(Some(&cookie), end));
        assert!(auth.sessions.is_empty());
    }
}

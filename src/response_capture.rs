//! Selective HTTPS response tee. Protocol/body handling follows Muninn's MIT
//! implementation; see licenses/MUNINN-MIT.txt. Only public www Reddit HTML is
//! copied; cookies, request bodies and authentication headers are never retained.
use bytes::Bytes;
use http_body_util::{combinators::UnsyncBoxBody, BodyExt, Full};
use hyper::{
    body::{Body, Frame, Incoming, SizeHint},
    header::HeaderMap,
    service::service_fn,
    Method, Request, Response, StatusCode, Uri,
};
use hyper_util::{
    client::legacy::{connect::HttpConnector, Client},
    rt::{TokioExecutor, TokioIo},
};
use std::{
    convert::Infallible,
    net::SocketAddr,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    task::{Context, Poll},
};
use tokio::{net::TcpStream, sync::mpsc};
type BoxError = Box<dyn std::error::Error + Send + Sync>;
type ResponseBody = UnsyncBoxBody<Bytes, BoxError>;
const CAPTURE_LIMIT: usize = 4 * 1024 * 1024;

pub struct CapturedResponse {
    pub generation: u64,
    pub url: String,
    pub encoding: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct CaptureFailure {
    pub generation: u64,
    pub error: String,
    pub retryable: bool,
    /// Only the path is needed to associate a failed document with a navigation.
    /// Never put request queries or response bodies into errors.
    pub document_path: Option<String>,
}

#[derive(Default)]
pub struct CaptureStats {
    pub requests: AtomicU64,
    pub responses: AtomicU64,
    pub bytes: AtomicU64,
    pub dropped: AtomicU64,
    pub tls_ok: AtomicU64,
    pub tls_failed: AtomicU64,
    pub last_status: AtomicU64,
}

#[derive(Clone, Default)]
struct PublicDns {
    #[cfg(test)]
    fixture: Option<SocketAddr>,
}
impl tower_service::Service<hyper_util::client::legacy::connect::dns::Name> for PublicDns {
    type Response = std::vec::IntoIter<SocketAddr>;
    type Error = std::io::Error;
    type Future =
        Pin<Box<dyn std::future::Future<Output = std::io::Result<Self::Response>> + Send>>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, name: hyper_util::client::legacy::connect::dns::Name) -> Self::Future {
        #[cfg(test)]
        if let Some(address) = self.fixture {
            assert_eq!(name.as_str(), "www.reddit.com");
            assert!(address.ip().is_loopback());
            return Box::pin(async move { Ok(vec![address].into_iter()) });
        }
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addresses: Vec<_> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|a| crate::proxy::public_address(a.ip()))
                .collect();
            if addresses.is_empty() {
                return Err(std::io::Error::other("No public upstream address"));
            }
            Ok(addresses.into_iter())
        })
    }
}

pub struct CaptureForwarder {
    client: Client<hyper_rustls::HttpsConnector<HttpConnector<PublicDns>>, ResponseBody>,
    pub stats: Arc<CaptureStats>,
    sender: mpsc::Sender<CapturedResponse>,
    failures: mpsc::Sender<CaptureFailure>,
}

impl CaptureForwarder {
    pub fn new(
        sender: mpsc::Sender<CapturedResponse>,
        failures: mpsc::Sender<CaptureFailure>,
    ) -> std::io::Result<Self> {
        Self::with_resolver(
            sender,
            failures,
            PublicDns::default(),
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
        )
    }

    fn with_resolver(
        sender: mpsc::Sender<CapturedResponse>,
        failures: mpsc::Sender<CaptureFailure>,
        dns: PublicDns,
        roots: rustls::RootCertStore,
    ) -> std::io::Result<Self> {
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(std::io::Error::other)?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let mut http = HttpConnector::new_with_resolver(dns);
        http.enforce_http(false);
        http.set_connect_timeout(Some(std::time::Duration::from_secs(15)));
        let https = hyper_rustls::HttpsConnectorBuilder::new()
            .with_tls_config(tls)
            .https_only()
            .enable_http1()
            .wrap_connector(http);
        Ok(Self {
            client: Client::builder(TokioExecutor::new()).build(https),
            stats: Arc::default(),
            sender,
            failures,
        })
    }

    pub async fn serve(
        self: Arc<Self>,
        socket: TcpStream,
        ca: Arc<crate::ca::Ca>,
        generation: u64,
        search_target: Option<Arc<str>>,
    ) -> std::io::Result<()> {
        let acceptor = tokio_rustls::TlsAcceptor::from(ca.server_config("www.reddit.com")?);
        let started = std::time::Instant::now();
        let handshake =
            tokio::time::timeout(std::time::Duration::from_secs(15), acceptor.accept(socket)).await;
        let tls = match handshake {
            Ok(Ok(tls)) => tls,
            failed => {
                let (kind, io_kind, detail, retryable) = match failed {
                    Ok(Err(error)) => {
                        let retryable = matches!(
                            error.kind(),
                            std::io::ErrorKind::UnexpectedEof
                                | std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::ConnectionAborted
                                | std::io::ErrorKind::BrokenPipe
                        );
                        (
                            "handshake",
                            format!("{:?}", error.kind()),
                            error.to_string(),
                            retryable,
                        )
                    }
                    Err(error) => ("timeout", "TimedOut".to_owned(), error.to_string(), false),
                    Ok(Ok(_)) => unreachable!(),
                };
                let message = format!("Source TLS {kind} failed: {detail}");
                self.stats.tls_failed.fetch_add(1, Ordering::Relaxed);
                let notified = self
                    .failures
                    .try_send(CaptureFailure {
                        generation,
                        error: message.clone(),
                        retryable,
                        document_path: None,
                    })
                    .is_ok();
                crate::diagnostics::event(
                    "proxy.tls_failed",
                    serde_json::json!({"generation":generation,"elapsed_ms":started.elapsed().as_millis() as u64,"kind":kind,"io_kind":io_kind,"error":detail,"retryable":retryable,"failure_notified":notified}),
                );
                return Err(std::io::Error::other(message));
            }
        };
        self.stats.tls_ok.fetch_add(1, Ordering::Relaxed);
        crate::diagnostics::event(
            "proxy.tls_ok",
            serde_json::json!({"generation":generation,"elapsed_ms":started.elapsed().as_millis() as u64}),
        );
        let service = service_fn(move |request| {
            self.clone().forward(request, generation, search_target.clone())
        });
        hyper::server::conn::http1::Builder::new()
            .serve_connection(TokioIo::new(tls), service)
            .await
            .map_err(std::io::Error::other)
    }

    async fn forward(
        self: Arc<Self>,
        request: Request<Incoming>,
        generation: u64,
        search_target: Option<Arc<str>>,
    ) -> Result<Response<ResponseBody>, Infallible> {
        self.stats.requests.fetch_add(1, Ordering::Relaxed);
        let (mut parts, body) = request.into_parts();
        let path = parts.uri.path().to_owned();
        let source_route = parts.uri.path_and_query().map_or("/", |p| p.as_str());
        if !request_allowed(&parts.method, &parts.uri, search_target.as_deref()) {
            return Ok(error_response(
                StatusCode::FORBIDDEN,
                "Only public community reads are enabled",
            ));
        }
        let search_partial = search_target.is_some();
        let started = std::time::Instant::now();
        crate::diagnostics::event(
            "proxy.request",
            serde_json::json!({"generation":generation,"route":if search_partial {"search_fragment"} else if path.contains("/comments/"){"post"}else{"listing"}}),
        );
        let target = format!("https://www.reddit.com{source_route}");
        let capture = parts.method == Method::GET;
        let document = capture && !search_partial
            && crate::browsing::public_content_path(parts.uri.path());
        strip_hop_headers(&mut parts.headers);
        parts.headers.insert(
            hyper::header::HOST,
            hyper::header::HeaderValue::from_static("www.reddit.com"),
        );
        parts.headers.insert(
            hyper::header::ACCEPT_ENCODING,
            hyper::header::HeaderValue::from_static("gzip"),
        );
        if search_partial {
            parts.headers.insert(
                hyper::header::ACCEPT,
                hyper::header::HeaderValue::from_static("text/vnd.reddit.partial+html, text/html"),
            );
        }
        // Force a full response so a browser's 304 cannot leave the structured
        // content store empty after eviction. No credential/header copy is kept.
        parts.headers.remove(hyper::header::IF_NONE_MATCH);
        parts.headers.remove(hyper::header::IF_MODIFIED_SINCE);
        let mut upstream = Request::from_parts(
            parts,
            body.map_err(|e| Box::new(e) as BoxError).boxed_unsync(),
        );
        *upstream.uri_mut() = target.parse().expect("fixed public upstream URL");
        let response = match tokio::time::timeout(
            std::time::Duration::from_secs(25),
            self.client.request(upstream),
        )
        .await
        {
            Ok(Ok(response)) => response,
            _ => {
                if search_partial {
                    self.fail_search_fragment(
                        generation,
                        "Reddit search continuation request failed",
                    );
                } else if document {
                    self.fail_document(generation, &path, "Reddit request failed before response headers");
                }
                crate::diagnostics::event(
                    "proxy.upstream_failed",
                    serde_json::json!({"generation":generation,"elapsed_ms":started.elapsed().as_millis() as u64}),
                );
                return Ok(error_response(
                    StatusCode::BAD_GATEWAY,
                    "Public source request failed",
                ));
            }
        };
        let (mut parts, body) = response.into_parts();
        crate::diagnostics::event(
            "proxy.headers",
            serde_json::json!({"generation":generation,"status":parts.status.as_u16(),"elapsed_ms":started.elapsed().as_millis() as u64}),
        );
        self.stats
            .last_status
            .store(parts.status.as_u16() as u64, Ordering::Relaxed);
        eprintln!(
            "proxy source response: status={}, generation={generation}",
            parts.status.as_u16()
        );
        let content_type = parts
            .headers
            .get(hyper::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok());
        let html = accepts_html_response(parts.status, content_type);
        if document && (parts.status.is_client_error() || parts.status.is_server_error()) {
            self.fail_document(generation, &path, &format!("Reddit returned HTTP {}", parts.status));
        }
        if search_partial && !html {
            // Do not hand WebKit redirects or non-HTML responses for this
            // exact-target load. Let the caller retry its original cursor.
            self.fail_search_fragment(
                generation,
                "Reddit did not return an HTML search continuation",
            );
            return Ok(error_response(
                StatusCode::BAD_GATEWAY,
                "Expected an HTML search continuation",
            ));
        }
        let encoding = parts
            .headers
            .get(hyper::header::CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        strip_hop_headers(&mut parts.headers);
        parts.headers.remove("alt-svc");
        if search_partial {
            // Top-level WebKit loads must consume the body (including Reddit's
            // custom partial MIME), not download it or execute fragment markup.
            // Classify above using the upstream MIME; tee the original bytes.
            make_search_fragment_inert(&mut parts.headers);
        }
        // SQLite is the content cache. A future acquisition must traverse the
        // proxy instead of being satisfied by the worker's HTTP disk cache.
        parts.headers.insert(
            hyper::header::CACHE_CONTROL,
            hyper::header::HeaderValue::from_static("no-store"),
        );
        let inner = body.map_err(|e| Box::new(e) as BoxError).boxed_unsync();
        let body = if capture && html {
            let stats = self.stats.clone();
            let sender = self.sender.clone();
            TeeBody {
                inner,
                buf: Vec::new(),
                cap: CAPTURE_LIMIT,
                overflow: false,
                on_done: Some(Box::new(move |bytes| {
                    crate::diagnostics::event("proxy.body_complete",serde_json::json!({"generation":generation,"bytes":bytes.len(),"elapsed_ms":started.elapsed().as_millis() as u64}));
                    stats.responses.fetch_add(1, Ordering::Relaxed);
                    stats.bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                    if sender
                        .try_send(CapturedResponse {
                            generation,
                            url: target,
                            encoding,
                            bytes,
                        })
                        .is_err()
                    {
                        stats.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                })),
            }
            .boxed_unsync()
        } else {
            inner
        };
        Ok(Response::from_parts(parts, body))
    }

    fn fail_search_fragment(&self, generation: u64, message: &str) {
        let _ = self.failures.try_send(CaptureFailure {
            generation,
            error: message.into(),
            retryable: false,
            document_path: None,
        });
    }

    fn fail_document(&self, generation: u64, path: &str, message: &str) {
        let _ = self.failures.try_send(CaptureFailure {
            generation,
            error: format!("{message}; cached content is preserved"),
            retryable: false,
            document_path: Some(path.to_owned()),
        });
    }
}

fn accepts_html_response(status: StatusCode, content_type: Option<&str>) -> bool {
    status == StatusCode::OK
        && content_type.is_some_and(|value| {
            let mime = value.split(';').next().unwrap_or_default().trim();
            mime.eq_ignore_ascii_case("text/html")
                || mime.eq_ignore_ascii_case("text/vnd.reddit.partial+html")
        })
}

fn make_search_fragment_inert(headers: &mut HeaderMap) {
    use hyper::header::{HeaderValue, CONTENT_DISPOSITION, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};

    headers.remove(CONTENT_DISPOSITION);
    headers.remove("refresh");
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
}

fn request_allowed(method: &Method, uri: &Uri, search_target: Option<&str>) -> bool {
    // The request's inner authority cannot change its CONNECT host.
    if uri.authority().is_some_and(|a| a.as_str() != "www.reddit.com") {
        return false;
    }
    if let Some(target) = search_target {
        return *method == Method::GET
            && matches!((uri.scheme_str(), uri.authority()), (None, None) | (Some("https"), Some(_)))
            && target.len()
                <= crate::browsing::MAX_SEARCH_TARGET_BYTES - "https://www.reddit.com".len()
            && uri.path_and_query().is_some_and(|route| route.as_str() == target)
            && crate::browsing::search_partial_path(uri.path(), uri.query());
    }
    matches!(*method, Method::GET | Method::HEAD)
        && (crate::browsing::public_content_path(uri.path())
            || crate::browsing::listing_partial_path(uri.path(), uri.query()))
}

fn error_response(status: StatusCode, message: &'static str) -> Response<ResponseBody> {
    let mut response = Response::new(
        Full::new(Bytes::from_static(message.as_bytes()))
            .map_err(|never| match never {})
            .boxed_unsync(),
    );
    *response.status_mut() = status;
    response
}

fn strip_hop_headers(headers: &mut HeaderMap) {
    let listed: Vec<_> = headers
        .get_all(hyper::header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(',').map(|part| part.trim().to_owned()))
        .collect();
    for name in [
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "proxy-connection",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
    for name in listed {
        headers.remove(name);
    }
}

// Streaming tee adapted from Muninn. Errors and oversized responses never
// publish a partial capture; all original frames still go to the webview.
struct TeeBody {
    inner: ResponseBody,
    buf: Vec<u8>,
    cap: usize,
    overflow: bool,
    on_done: Option<Box<dyn FnOnce(Vec<u8>) + Send>>,
}
impl TeeBody {
    fn finish(&mut self) {
        if let Some(done) = self.on_done.take() {
            if !self.overflow {
                done(std::mem::take(&mut self.buf));
            }
        }
    }
}
impl Body for TeeBody {
    type Data = Bytes;
    type Error = BoxError;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        let this = &mut *self;
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(bytes) = frame.data_ref() {
                    if !this.overflow {
                        if this.buf.len() + bytes.len() > this.cap {
                            this.overflow = true;
                            this.buf.clear();
                        } else {
                            this.buf.extend_from_slice(bytes);
                        }
                    }
                }
                if this.inner.is_end_stream() {
                    this.finish();
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(None) => {
                this.finish();
                Poll::Ready(None)
            }
            Poll::Ready(Some(Err(error))) => {
                this.on_done.take();
                Poll::Ready(Some(Err(error)))
            }
            other => other,
        }
    }
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

#[cfg(test)]
mod pipeline_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::VecDeque, sync::Mutex};

    #[test]
    fn search_epoch_only_allows_the_exact_validated_fragment_get() {
        let target = "/svc/shreddit/r/rust/search/?q=rust+async&sort=new&t=week&cursor=next";
        let public = "/r/rust/search/?q=rust+async&restrict_sr=on&sort=new&t=week";
        let listing = "/svc/shreddit/community-more-posts/new/?name=rust&after=abc";
        let allowed = |method: &Method, route: &str, awaited: Option<&str>| {
            request_allowed(method, &route.parse().unwrap(), awaited)
        };
        assert!(allowed(&Method::GET, target, Some(target)));
        assert!(allowed(&Method::GET, &format!("https://www.reddit.com{target}"), Some(target)));
        assert!(!allowed(&Method::HEAD, target, Some(target)));
        assert!(!allowed(&Method::POST, target, Some(target)));
        assert!(!allowed(&Method::GET, target, None));
        for route in [public, listing] {
            assert!(allowed(&Method::GET, route, None));
            assert!(allowed(&Method::HEAD, route, None));
            assert!(!allowed(&Method::GET, route, Some(target)));
            assert!(!allowed(&Method::GET, route, Some(route)));
        }
        for other in [
            target.replace("cursor=next", "cursor=other"),
            target.replace("rust+async", "rust%20async"),
            format!("https://old.reddit.com{target}"),
            format!("http://www.reddit.com{target}"),
        ] {
            assert!(!allowed(&Method::GET, &other, Some(target)));
        }
        let malformed = format!("{target}&q=again");
        assert!(!allowed(&Method::GET, &malformed, Some(&malformed)));
    }

    #[test]
    fn search_fragment_accepts_only_ok_html_and_delivers_it_as_plain_text() {
        use hyper::header::{
            HeaderValue, CONTENT_DISPOSITION, CONTENT_ENCODING, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS,
        };

        let mime = "Text/Vnd.Reddit.Partial+HTML; charset=utf-8";
        assert!(accepts_html_response(StatusCode::OK, Some(mime)));
        assert!(accepts_html_response(StatusCode::OK, Some("text/html")));
        assert!(!accepts_html_response(StatusCode::FOUND, Some(mime)));
        assert!(!accepts_html_response(StatusCode::PARTIAL_CONTENT, Some(mime)));
        assert!(!accepts_html_response(StatusCode::OK, Some("text/html-extra")));
        assert!(!accepts_html_response(StatusCode::OK, None));

        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(mime));
        headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        headers.insert(CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
        headers.insert("refresh", HeaderValue::from_static("0; url=/search/"));
        make_search_fragment_inert(&mut headers);
        assert_eq!(headers[CONTENT_TYPE], "text/plain; charset=utf-8");
        assert_eq!(headers[X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[CONTENT_ENCODING], "gzip");
        assert!(!headers.contains_key(CONTENT_DISPOSITION));
        assert!(!headers.contains_key("refresh"));
    }

    struct Frames(VecDeque<Result<Frame<Bytes>, BoxError>>);
    impl Body for Frames {
        type Data = Bytes;
        type Error = BoxError;
        fn poll_frame(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
            Poll::Ready(self.0.pop_front())
        }
        fn is_end_stream(&self) -> bool {
            self.0.is_empty()
        }
    }
    fn tee(
        frames: Vec<Result<Frame<Bytes>, BoxError>>,
        cap: usize,
        published: Arc<Mutex<Option<Vec<u8>>>>,
    ) -> TeeBody {
        TeeBody {
            inner: Frames(frames.into()).boxed_unsync(),
            buf: Vec::new(),
            cap,
            overflow: false,
            on_done: Some(Box::new(move |bytes| {
                *published.lock().unwrap() = Some(bytes)
            })),
        }
    }
    #[tokio::test]
    async fn tee_preserves_frames_and_publishes_only_complete_bounded_bodies() {
        let published = Arc::new(Mutex::new(None));
        let body = tee(
            vec![
                Ok(Frame::data(Bytes::from_static(b"abc"))),
                Ok(Frame::data(Bytes::from_static(b"def"))),
            ],
            6,
            published.clone(),
        );
        assert_eq!(
            body.collect().await.unwrap().to_bytes(),
            Bytes::from_static(b"abcdef")
        );
        assert_eq!(
            published.lock().unwrap().as_deref(),
            Some(b"abcdef".as_slice())
        );
        let published = Arc::new(Mutex::new(None));
        let body = tee(
            vec![Ok(Frame::data(Bytes::from_static(b"abcdef")))],
            5,
            published.clone(),
        );
        assert_eq!(
            body.collect().await.unwrap().to_bytes(),
            Bytes::from_static(b"abcdef")
        );
        assert!(published.lock().unwrap().is_none());
    }
    #[tokio::test]
    async fn failed_or_abandoned_response_never_publishes_a_partial_capture() {
        let published = Arc::new(Mutex::new(None));
        let body = tee(
            vec![
                Ok(Frame::data(Bytes::from_static(b"abc"))),
                Err(std::io::Error::other("interrupted").into()),
            ],
            10,
            published.clone(),
        );
        assert!(body.collect().await.is_err());
        assert!(published.lock().unwrap().is_none());
        let published = Arc::new(Mutex::new(None));
        let mut body = tee(
            vec![
                Ok(Frame::data(Bytes::from_static(b"abc"))),
                Ok(Frame::data(Bytes::from_static(b"def"))),
            ],
            10,
            published.clone(),
        );
        assert!(body.frame().await.unwrap().is_ok());
        drop(body);
        assert!(published.lock().unwrap().is_none());
    }
}

//! Two independent trust roots, a synthetic HTTPS origin and the real loopback
//! proxy. No browser profile, public DNS or external Reddit traffic is involved.
use super::*;
use crate::{ca::Ca, desktop::DesktopStore, proxy::BrowserProxy, reddit_html};
use rustls::pki_types::CertificateDer;
use std::{io::Write, path::PathBuf, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};

const HOST: &str = "www.reddit.com";
const LIST: &str = "/r/soccer/hot/";
const POST: &str = "/r/soccer/comments/a1/story/";
const ROW: &str = r#"<shreddit-post id="t3_a1" post-title="A story" permalink="/r/soccer/comments/a1/story/" comment-count="7"></shreddit-post>"#;
const COMMENT: &str = r#"<shreddit-comment thingid="t1_c1" postid="t3_a1" parentid="t3_a1" permalink="/r/soccer/comments/a1/comment/c1"><div slot="comment">Saved reply</div></shreddit-comment>"#;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn roots(ca: &Ca) -> rustls::RootCertStore {
    let mut store = rustls::RootCertStore::empty();
    store
        .add(CertificateDer::from(ca.cert_der().to_vec()))
        .unwrap();
    store
}

async fn headers(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        assert!(bytes.len() < 8192);
        bytes.push(stream.read_u8().await.unwrap());
    }
    String::from_utf8(bytes).unwrap().to_ascii_lowercase()
}

async fn fetch(proxy: &BrowserProxy, path: &str) -> (StatusCode, Bytes) {
    let mut socket = TcpStream::connect(proxy.address).await.unwrap();
    socket
        .write_all(b"CONNECT www.reddit.com:443 HTTP/1.1\r\nHost: www.reddit.com:443\r\n\r\n")
        .await
        .unwrap();
    assert!(headers(&mut socket).await.starts_with("http/1.1 200 "));
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots(&proxy.ca().unwrap()))
    .with_no_client_auth();
    let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(HOST.try_into().unwrap(), socket)
        .await
        .unwrap();
    let (mut client, connection) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
        .await
        .unwrap();
    tokio::spawn(connection);
    let req = Request::get(path)
        .header("host", HOST)
        .header("if-none-match", "\"old\"")
        .header("if-modified-since", "Sun, 01 Nov 2026 10:00:00 GMT")
        .body(Full::new(Bytes::new()))
        .unwrap();
    let response = client.send_request(req).await.unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let status = response.status();
    (
        status,
        response.into_body().collect().await.unwrap().to_bytes(),
    )
}

#[tokio::test]
async fn https_listing_detail_refresh_and_denial_preserve_downloaded_discussion() {
    timeout(Duration::from_secs(15), capture_round_trip())
        .await
        .unwrap();
}

async fn capture_round_trip() {
    let mut id = [0; 8];
    getrandom::fill(&mut id).unwrap();
    let dir =
        Scratch(std::env::temp_dir().join(format!("hrungnir-tee-{:x}", u64::from_ne_bytes(id))));
    std::fs::create_dir(&dir.0).unwrap();
    let origin = Ca::load_or_create(&dir.0.join("origin")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dns = PublicDns {
        fixture: Some(listener.local_addr().unwrap()),
    };
    let ca = Arc::new(Ca::load_or_create(&dir.0.join("client")).unwrap());
    let proxy = BrowserProxy::start_inner(Some(ca), |sender, failures| {
        CaptureForwarder::with_resolver(sender, failures, dns, roots(&origin))
    })
    .await
    .unwrap();
    let mut captures = proxy.take_captures().unwrap();
    let mut failures = proxy.take_failures().unwrap();
    let store = DesktopStore::new(dir.0.join("cache.sqlite"));
    let accept = tokio_rustls::TlsAcceptor::from(origin.server_config(HOST).unwrap());
    for (path, status, html) in [
        (LIST, 200, ROW.to_owned()),
        (POST, 200, format!("{ROW}{COMMENT}")),
        (LIST, 200, ROW.to_owned()),
        ("/r/soccer/hot/?t=day", 429, "Unavailable".to_owned()),
    ] {
        let generation = proxy.begin_acquisition();
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(html.as_bytes()).unwrap();
        let body = encoder.finish().unwrap();
        let upstream = async {
            let (socket, _) = listener.accept().await.unwrap();
            let mut stream = accept.accept(socket).await.unwrap();
            let head = headers(&mut stream).await;
            assert!(head.starts_with(&format!("get {path} http/1.1\r\n")));
            assert!(head.contains("host: www.reddit.com\r\n"));
            assert!(head.contains("accept-encoding: gzip\r\n"));
            assert!(!head.contains("if-none-match:") && !head.contains("if-modified-since:"));
            let head = format!("HTTP/1.1 {status} Fixture\r\nContent-Type: text/html; charset=utf-8\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            stream.write_all(head.as_bytes()).await.unwrap();
            stream.write_all(&body).await.unwrap();
            stream.shutdown().await.unwrap();
        };
        let ((), (code, delivered)) = tokio::join!(upstream, fetch(&proxy, path));
        assert_eq!(code.as_u16(), status);
        assert_eq!(delivered.as_ref(), body.as_slice());
        if status != 200 {
            let failure = failures.recv().await.unwrap();
            assert_eq!(failure.generation, generation);
            assert_eq!(failure.document_path.as_deref(), Some(LIST));
            assert!(failure.error.contains("429") && !failure.error.contains("t=day"));
            assert!(captures.try_recv().is_err());
            continue;
        }
        let capture = captures.recv().await.unwrap();
        assert_eq!(capture.generation, generation);
        assert_eq!(capture.url, format!("https://{HOST}{path}"));
        assert_eq!(capture.bytes, body);
        let page = reddit_html::parse_native(capture).unwrap();
        assert_eq!(page.page().threads[0].id, "t3_a1");
        store.capture_native_page(page).unwrap();
        if path == POST {
            assert_eq!(store.read("t3_a1").unwrap().unwrap().comments.len(), 1);
        }
    }
    proxy.set_online(false);
    let reopened = DesktopStore::new(dir.0.join("cache.sqlite"));
    let thread = reopened.read("t3_a1").unwrap().unwrap();
    assert_eq!(thread.comments.len(), 1);
    assert_eq!(thread.comments[0].body, "Saved reply");
    let stats = proxy.status().response_stats.unwrap();
    assert_eq!(stats["responses"], 3);
    assert_eq!(stats["dropped"], 0);
}

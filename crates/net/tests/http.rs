//! HTTP behaviour against a local server: statuses, headers, decoding, redirects, limits,
//! timeouts, keep-alive, proxies and route switching.

mod common;

use std::sync::Arc;
use std::time::Duration;

use async_compression::tokio::bufread::{BrotliEncoder, GzipEncoder};
use common::{FakeProxy, HOST, Reply, Server, client_for, response};
use parking_lot::Mutex;
use streamchat_core::net::{Http, Method, NetError, Request, USER_AGENT};
use streamchat_net::{MeasureLimits, NetClient, NetOptions, ProxyKind, Route, Strategy, parse_proxy};
use tokio::io::AsyncReadExt;

async fn compress(text: &[u8], brotli: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if brotli {
        BrotliEncoder::new(text).read_to_end(&mut out).await.unwrap();
    } else {
        GzipEncoder::new(text).read_to_end(&mut out).await.unwrap();
    }
    out
}

#[tokio::test]
async fn any_status_is_a_response_with_lower_case_headers() {
    let server = Server::start(|_| Reply::Bytes(response(404, &[("X-Thing", "Yes")], b"nothing here"))).await;
    let client = client_for(&server);
    let r = client.send(Request::get(server.url("/missing?q=1"))).await.unwrap();
    assert_eq!(r.status, 404);
    assert_eq!(r.text(), "nothing here");
    assert!(r.headers.iter().any(|(k, v)| k == "x-thing" && v == "Yes"));
    assert_eq!(r.url, server.url("/missing?q=1"));
    assert_eq!(r.json::<serde_json::Value>(), Err(NetError::Status(404)));
    let seen = &server.requests()[0];
    assert_eq!((seen.method.as_str(), seen.path.as_str()), ("GET", "/missing?q=1"));
    assert_eq!(seen.header("user-agent"), Some(USER_AGENT));
    assert_eq!(seen.header("accept-encoding"), Some("gzip, deflate, br"));
    assert_eq!(seen.header("host"), Some(format!("{HOST}:{}", server.addr.port()).as_str()));
}

#[tokio::test]
async fn request_headers_and_body_are_sent() {
    let server = Server::start(|_| Reply::Bytes(response(200, &[], b"{}"))).await;
    let client = client_for(&server);
    let req = Request::post_json(server.url("/api"), &serde_json::json!({"a": 1}))
        .header("User-Agent", "Mozilla/5.0")
        .header("Accept-Encoding", "identity");
    client.send(req).await.unwrap();
    let seen = &server.requests()[0];
    assert_eq!(seen.method, "POST");
    assert_eq!(seen.body, br#"{"a":1}"#);
    assert_eq!(seen.header("content-type"), Some("application/json"));
    assert_eq!(seen.header("user-agent"), Some("Mozilla/5.0"));
    assert_eq!(seen.header("accept-encoding"), Some("identity"));
    assert_eq!(seen.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("user-agent")).count(), 1);
}

#[tokio::test]
async fn gzip_and_brotli_are_decoded() {
    let text = "чат ".repeat(2000).into_bytes();
    let (gz, br) = (compress(&text, false).await, compress(&text, true).await);
    let server = Server::start(move |seen| match seen.path.as_str() {
        "/gz" => Reply::Bytes(response(200, &[("Content-Encoding", "gzip")], &gz)),
        _ => Reply::Bytes(response(200, &[("Content-Encoding", "br")], &br)),
    })
    .await;
    let client = client_for(&server);
    assert_eq!(client.send(Request::get(server.url("/gz"))).await.unwrap().body, text);
    assert_eq!(client.send(Request::get(server.url("/br"))).await.unwrap().body, text);
    let small = Request::get(server.url("/gz")).max_body(1000);
    assert_eq!(client.send(small).await.err(), Some(NetError::TooLarge), "the decoded size counts");
}

#[tokio::test]
async fn body_size_is_capped() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/declared" => Reply::Bytes(response(200, &[], &[b'a'; 5000])),
        _ => {
            // chunked, so the size is only known while reading
            let mut out = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
            for _ in 0..5 {
                out.extend_from_slice(b"3e8\r\n");
                out.extend_from_slice(&[b'b'; 1000]);
                out.extend_from_slice(b"\r\n");
            }
            out.extend_from_slice(b"0\r\n\r\n");
            Reply::Bytes(out)
        }
    })
    .await;
    let client = client_for(&server);
    for path in ["/declared", "/chunked"] {
        let r = client.send(Request::get(server.url(path)).max_body(4999)).await;
        assert_eq!(r.err(), Some(NetError::TooLarge), "{path}");
        let r = client.send(Request::get(server.url(path)).max_body(5000)).await.unwrap();
        assert_eq!(r.body.len(), 5000, "{path}");
    }
}

#[tokio::test]
async fn redirects_are_followed_with_browser_rules() {
    let server = Server::start(|seen| {
        let to = |status: u16, location: &str| Reply::Bytes(response(status, &[("Location", location)], b""));
        match seen.path.as_str() {
            "/a" => to(302, "/b"),
            "/b" => to(301, "c"),
            "/post303" => to(303, "/final"),
            "/post302" => to(302, "/final"),
            "/post307" => to(307, "/final"),
            "/nowhere" => Reply::Bytes(response(302, &[], b"no location")),
            _ => Reply::Bytes(response(200, &[], format!("{} {}", seen.method, seen.body.len()).as_bytes())),
        }
    })
    .await;
    let client = client_for(&server);
    let r = client.send(Request::get(server.url("/a"))).await.unwrap();
    assert_eq!((r.status, r.url.clone()), (200, server.url("/c")));
    let r = client.send(Request::get(server.url("/a")).redirects(0)).await.unwrap();
    assert_eq!((r.status, r.header("location")), (302, Some("/b")));
    let r = client.send(Request::get(server.url("/a")).redirects(1)).await.unwrap();
    assert_eq!((r.status, r.url.clone()), (301, server.url("/b")));
    for (path, expect) in [("/post303", "GET 0"), ("/post302", "GET 0"), ("/post307", "POST 4")] {
        let req = Request::post(server.url(path), "body").header("Content-Type", "text/plain");
        let r = client.send(req).await.unwrap();
        assert_eq!(r.text(), expect, "{path}");
    }
    let put = Request::post(server.url("/post303"), "body").method(Method::Put);
    assert_eq!(client.send(put).await.unwrap().text(), "GET 0");
    let r = client.send(Request::get(server.url("/nowhere"))).await.unwrap();
    assert_eq!(r.status, 302);
    let final_request = server.requests().into_iter().find(|s| s.path == "/final" && s.method == "GET").unwrap();
    assert_eq!(final_request.header("content-type"), None);
}

#[tokio::test]
async fn timeouts_tell_slow_from_dead() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/hang" => Reply::Hang,
        _ => Reply::Trickle(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n".to_vec(), Duration::from_millis(50)),
    })
    .await;
    let client = client_for(&server);
    let quick = |path: &str| Request::get(server.url(path)).timeout(Duration::from_millis(400));
    assert_eq!(client.send(quick("/hang")).await.err(), Some(NetError::Timeout { received: false }));
    assert_eq!(client.send(quick("/slow")).await.err(), Some(NetError::Timeout { received: true }));
    let dead = NetClient::new(NetOptions::default());
    let unreachable = Request::get("http://127.0.0.1:9/").timeout(Duration::from_secs(5));
    assert!(dead.send(unreachable).await.unwrap_err().is_connection());
    assert!(matches!(dead.send(Request::get("ftp://x/")).await, Err(NetError::BadUrl(_))));
    assert!(matches!(dead.send(Request::get("not a url")).await, Err(NetError::BadUrl(_))));
}

#[tokio::test]
async fn connections_are_reused_until_the_path_changes() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/close" => Reply::Close(response(200, &[("Connection", "close")], b"bye")),
        _ => Reply::Bytes(response(200, &[], b"ok")),
    })
    .await;
    let proxy = FakeProxy::http(server.addr, None).await;
    let client = client_for(&server);
    for _ in 0..3 {
        client.send(Request::get(server.url("/"))).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(server.connections(), 1, "keep-alive");
    // a bypass does not concern this host: the connection stays usable
    assert!(client.set_route(Route::Bypass { strategy: Strategy::Split }));
    client.send(Request::get(server.url("/"))).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(server.connections(), 1);
    // a proxy does: the old connection must not be reused
    let route =
        parse_proxy(&format!("127.0.0.1:{}", proxy.addr.port())).unwrap().unwrap().route(ProxyKind::HttpConnect);
    assert!(client.set_route(route.clone()));
    assert!(!client.set_route(route));
    client.send(Request::get(server.url("/"))).await.unwrap();
    assert_eq!(server.connections(), 2);
    assert_eq!(proxy.log.lock().targets, vec![format!("{HOST}:{}", server.addr.port())]);
    // the server closing the connection is fine too
    client.send(Request::get(server.url("/close"))).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    client.send(Request::get(server.url("/"))).await.unwrap();
    assert_eq!(server.connections(), 3);
}

#[tokio::test]
async fn http_connect_proxy_with_basic_auth() {
    let server = Server::start(|_| Reply::Bytes(response(200, &[], b"through"))).await;
    let proxy = FakeProxy::http(server.addr, Some("user:p@ss:word")).await;
    let client = client_for(&server);
    let good = parse_proxy(&format!("http://user:p%40ss:word@127.0.0.1:{}", proxy.addr.port())).unwrap().unwrap();
    client.set_route(good.route(ProxyKind::HttpConnect));
    assert_eq!(client.send(Request::get(server.url("/"))).await.unwrap().text(), "through");
    // never-routed hosts ignore the proxy
    let direct = client.send(Request::get(format!("http://127.0.0.1:{}/", server.addr.port()))).await.unwrap();
    assert_eq!(direct.status, 200);
    assert_eq!(proxy.log.lock().targets.len(), 1);
    let bad = parse_proxy(&format!("http://user:wrong@127.0.0.1:{}", proxy.addr.port())).unwrap().unwrap();
    client.set_route(bad.route(ProxyKind::HttpConnect));
    let err = client.send(Request::get(server.url("/"))).await.unwrap_err();
    assert_eq!(err, NetError::Connect("proxy: answered HTTP/1.1 407 Proxy Authentication Required".into()));
    assert_eq!(proxy.log.lock().credentials, vec!["user:p@ss:word".to_string(), "user:wrong".to_string()]);
}

#[tokio::test]
async fn socks5_proxy_with_password_uses_domain_names() {
    let server = Server::start(|_| Reply::Bytes(response(200, &[], b"socks"))).await;
    let proxy = FakeProxy::socks5(server.addr, Some("me:secret")).await;
    let client = client_for(&server);
    let spec = parse_proxy(&format!("socks5://me:secret@127.0.0.1:{}", proxy.addr.port())).unwrap().unwrap();
    client.set_route(spec.route(ProxyKind::Socks5));
    assert_eq!(client.send(Request::get(server.url("/"))).await.unwrap().text(), "socks");
    assert_eq!(proxy.log.lock().targets, vec![format!("{HOST}:{}", server.addr.port())]);
    let anonymous = parse_proxy(&format!("socks5://127.0.0.1:{}", proxy.addr.port())).unwrap().unwrap();
    client.set_route(anonymous.route(ProxyKind::Socks5));
    let err = client.send(Request::get(server.url("/"))).await.unwrap_err();
    assert_eq!(err, NetError::Connect("proxy: SOCKS5 requires a user name and password".into()));
}

#[tokio::test]
async fn a_route_change_ends_requests_on_the_old_path() {
    let server = Server::start(|_| Reply::Hang).await;
    let client = client_for(&server);
    let pending = tokio::spawn({
        let client = client.clone();
        let url = server.url("/hang");
        async move { client.send(Request::get(url)).await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let proxy = parse_proxy("127.0.0.1:9").unwrap().unwrap();
    client.set_route(proxy.route(ProxyKind::Socks5));
    let result = tokio::time::timeout(Duration::from_secs(2), pending).await.unwrap().unwrap();
    assert_eq!(result.err(), Some(NetError::Connect("the route changed".into())));
}

#[tokio::test]
async fn the_observer_hears_about_every_request() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/hang" => Reply::Hang,
        _ => Reply::Bytes(response(500, &[], b"")),
    })
    .await;
    let client = client_for(&server);
    type Heard = Vec<(String, Result<Duration, NetError>)>;
    let heard: Arc<Mutex<Heard>> = Arc::default();
    let sink = heard.clone();
    client.set_observer(Some(Arc::new(move |url: &str, outcome: Result<Duration, (&NetError, Duration)>| {
        sink.lock().push((url.to_string(), outcome.map_err(|(e, _)| e.clone())));
    })));
    client.send(Request::get(server.url("/fail"))).await.unwrap();
    let _ = client.send(Request::get(server.url("/hang")).timeout(Duration::from_millis(200))).await;
    client.set_observer(None);
    client.send(Request::get(server.url("/fail"))).await.unwrap();
    let heard = heard.lock();
    assert_eq!(heard.len(), 2);
    assert_eq!(heard[0].0, server.url("/fail"));
    assert!(heard[0].1.is_ok(), "an HTTP 500 is still a finished request");
    assert_eq!(heard[1].1, Err(NetError::Timeout { received: false }));
}

#[tokio::test]
async fn measure_counts_raw_bytes_along_any_route() {
    let big = vec![b'z'; 100_000];
    let server = Server::start(move |seen| match seen.path.as_str() {
        "/204" => Reply::Close(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec()),
        "/slow" => Reply::Trickle(b"HTTP/1.1 200 OK\r\n\r\n".to_vec(), Duration::from_millis(20)),
        "/junk" => Reply::Close(b"SSH-2.0-OpenSSH\r\n".to_vec()),
        _ => Reply::Close(response(200, &[], &big)),
    })
    .await;
    let proxy = FakeProxy::socks5(server.addr, None).await;
    let client = client_for(&server);
    let m = client.measure(&Route::Direct, &server.url("/204"), MeasureLimits::default()).await;
    assert_eq!((m.status, m.closed, m.error.clone()), (Some(204), true, None));
    let m = client.measure(&Route::Direct, &server.url("/big"), MeasureLimits::default()).await;
    assert_eq!(m.status, Some(200));
    assert!(m.closed && m.bytes > 100_000);
    let limits = MeasureLimits { max_bytes: 10_000, ..MeasureLimits::default() };
    let m = client.measure(&Route::Direct, &server.url("/big"), limits).await;
    assert!(!m.closed && m.bytes >= 10_000 && m.error.is_none());
    let limits = MeasureLimits { timeout: Duration::from_millis(300), ..MeasureLimits::default() };
    let m = client.measure(&Route::Direct, &server.url("/slow"), limits).await;
    assert_eq!((m.status, m.error.clone()), (Some(200), Some(NetError::Timeout { received: true })));
    assert!(m.bytes > 19);
    let m = client.measure(&Route::Direct, &server.url("/junk"), MeasureLimits::default()).await;
    assert!(matches!(m.error, Some(NetError::Protocol(_))));
    // through a proxy that is not the active route
    let socks = parse_proxy(&format!("socks5://127.0.0.1:{}", proxy.addr.port())).unwrap().unwrap();
    let m = client.measure(&socks.route(ProxyKind::Socks5), &server.url("/204"), MeasureLimits::default()).await;
    assert_eq!(m.status, Some(204));
    assert_eq!(client.route(), Route::Direct);
    let seen = server.requests().into_iter().find(|s| s.path == "/204").unwrap();
    assert_eq!(seen.header("connection"), Some("close"));
    assert_eq!(seen.header("accept-encoding"), None);
}

#[tokio::test]
async fn a_panicking_observer_does_not_break_the_request() {
    let server = Server::start(|_| Reply::Bytes(response(200, &[], b"fine"))).await;
    let client = client_for(&server);
    client.set_observer(Some(Arc::new(|_: &str, _: Result<Duration, (&NetError, Duration)>| panic!("observer bug"))));
    let r = client.send(Request::get(server.url("/"))).await.unwrap();
    assert_eq!(r.text(), "fine");
}

#[tokio::test]
async fn a_request_that_got_a_partial_answer_is_not_sent_twice() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/partial" => Reply::Close(b"HTTP/1.1 200 OK\r\nContent-Le".to_vec()),
        _ => Reply::Bytes(response(200, &[], b"ok")),
    })
    .await;
    let client = client_for(&server);
    client.send(Request::get(server.url("/"))).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let err = client.send(Request::post(server.url("/partial"), "once")).await.unwrap_err();
    assert!(matches!(err, NetError::Protocol(_) | NetError::Connect(_)), "{err:?}");
    assert_eq!(server.connections(), 1, "the pooled connection was used");
    assert_eq!(server.requests().iter().filter(|s| s.path == "/partial").count(), 1);
}

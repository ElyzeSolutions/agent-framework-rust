//! Which requests the ready handler sends, and what it gives back.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_declarative::{
    DefaultHttpRequestHandler, HttpClient, HttpRequestHandler as _, HttpRequestInfo,
    HttpRequestResult,
};
use agent_framework_testkit::in_time;
use agent_framework_transport::{Body, TransportError};
use bytes::Bytes;
use http::{Request, Response};

use crate::support::http::{Parts, Web, answer, get, pairs, streamed};
use crate::support::site::{Reply, Site};

const URL: &str = "https://api.example.test/resource";
const LIMIT: usize = 10 * 1024 * 1024;

fn to(servers: &[&str], web: &Web) -> DefaultHttpRequestHandler {
    let handler = DefaultHttpRequestHandler::to(servers).unwrap();
    handler.client(web.clone())
}

async fn send(web: &Web, request: HttpRequestInfo) -> Result<HttpRequestResult, Error> {
    let handler = to(&["https://api.example.test"], web);
    in_time(handler.send(request)).await
}

/// Refuses the request before it chooses a client.
async fn refuses(servers: &[&str], request: HttpRequestInfo) -> String {
    let chosen = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&chosen);
    let handler = DefaultHttpRequestHandler::to(servers).unwrap();
    let handler = handler.choose_client(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
        async { Ok(Some(Arc::new(Web::ok()) as Arc<dyn HttpClient>)) }
    });
    let error = in_time(handler.send(request)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    assert_eq!(chosen.load(Ordering::SeqCst), 0);
    error.to_string()
}

#[tokio::test]
async fn send_async_without_allowed_hosts_rejects_before_transport_async() {
    let error = refuses(&[], get(URL)).await;
    let expected = "The program does not allow requests to https://api.example.test";
    assert_eq!(error, expected);
}

#[tokio::test]
async fn send_async_rejects_workflow_host_header_before_factory_async() {
    for (name, value) in [
        ("Host", "other.example.test"),
        ("hOsT", "api.example.test"),
        ("Transfer-Encoding", "chunked"),
        ("Content-Length", "5"),
    ] {
        let mut request = get(URL);
        request.headers = pairs(&[(name, value)]);
        let error = refuses(&["https://api.example.test"], request).await;
        assert!(
            error.contains(&name[1..4]) || error.contains("Host"),
            "{error}"
        );
    }
}

/// A program names a server with its scheme. .NET takes `https` when nothing else is there, and reads a dot at the end away.
#[tokio::test]
async fn send_async_allows_exact_configured_host_async() {
    for (server, url) in [
        (
            "https://api.example.test",
            "https://API.EXAMPLE.TEST/resource",
        ),
        ("https://API.EXAMPLE.TEST", URL),
        (
            "https://b\u{fc}cher.example",
            "https://xn--bcher-kva.example/resource",
        ),
        (
            "https://xn--bcher-kva.example",
            "https://b\u{fc}cher.example/resource",
        ),
        (
            "https://api.example.test",
            "https://api.example.test:443/resource",
        ),
        ("https://api.example.test:443", URL),
        (
            "https://api.example.test:1",
            "https://api.example.test:1/resource",
        ),
        (
            "https://api.example.test:65535",
            "https://api.example.test:65535/resource",
        ),
        (
            "http://api.example.test:443",
            "http://api.example.test:443/resource",
        ),
        (
            "http://api.example.test:80",
            "http://api.example.test/resource",
        ),
        ("https://127.0.0.1", "https://127.1/resource"),
        ("http://10.0.0.1:8080", "http://10.0.0.1:8080/resource"),
        ("https://[::1]", "https://[::1]:443/resource"),
        (
            "https://[2001:db8::1]:8443",
            "https://[2001:db8:0::1]:8443/resource",
        ),
    ] {
        let web = Web::ok();
        let answer = in_time(to(&[server], &web).send(get(url))).await.unwrap();
        assert!(answer.is_success(), "{url}");
        assert_eq!(web.got().len(), 1);
    }
}

#[tokio::test]
async fn send_async_rejects_unlisted_host_before_factory_async() {
    for url in [
        "https://other.example.test/",
        "https://sub.api.example.test/",
        "https://api.example.test.other.test/",
        "https://api.example.test@other.test/",
        "http://127.0.0.1/",
    ] {
        let error = refuses(&["https://api.example.test"], get(url)).await;
        assert!(error.contains("does not allow"), "{error}");
    }
}

#[tokio::test]
async fn send_async_rejects_unlisted_port_before_factory_async() {
    for (server, url) in [
        ("https://api.example.test", "http://api.example.test/"),
        ("https://api.example.test", "https://api.example.test:8443/"),
        ("https://api.example.test:8443", "https://api.example.test/"),
        (
            "https://api.example.test:8443",
            "https://api.example.test:8080/",
        ),
        ("https://[::1]", "http://[::1]/"),
        ("https://[::1]:8443", "https://[::1]/"),
    ] {
        let error = refuses(&[server], get(url)).await;
        assert!(error.contains("does not allow"), "{error}");
    }
}

#[test]
fn constructor_rejects_invalid_allowed_host() {
    for server in [
        "",
        " ",
        "api.example.test",
        "https://*.example.test",
        "https://api.example.test:abc",
        "https://api.example.test:0",
        "https://api.example.test:-1",
        "https://api.example.test:+443",
        "https://api.example.test:65536",
        "https://api.example.test:999999999999",
        "https://api.example.test:443/path",
        "https://[::1]:65536",
        "https://::1:443",
        "https://api.example.test/path",
        "https://api.example.test?query",
        "https://user@api.example.test",
    ] {
        let handler = DefaultHttpRequestHandler::to([server]);
        assert!(handler.is_err(), "{server}");
    }
}

#[tokio::test]
async fn send_async_rejects_non_http_scheme_async() {
    for url in ["file:///resource", "ftp://api.example.test/resource"] {
        let error = refuses(&["https://api.example.test"], get(url)).await;
        assert!(error.contains("HTTP or HTTPS"), "{error}");
    }
}

#[tokio::test]
async fn send_async_with_factory_client_allows_configured_local_host_async() {
    let site = Site::start(|_| Some(Reply::new(200, &[], "ok"))).await;
    let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
    let handler = handler.client(reqwest::Client::new());
    let answer = in_time(handler.send(get(&site.url))).await.unwrap();
    assert_eq!(answer.body, "ok");
}

#[tokio::test]
async fn send_async_maps_all_known_methods_async() {
    for method in ["GET", "POST", "PUT", "PATCH", "DELETE", "CUSTOM"] {
        let web = Web::ok();
        send(&web, HttpRequestInfo::new(method, URL)).await.unwrap();
        assert_eq!(web.one().method(), method);
    }
}

#[tokio::test]
async fn send_async_normalizes_whitespace_around_custom_method_async() {
    let web = Web::ok();
    let request = HttpRequestInfo::new("  custom  ", URL);
    send(&web, request).await.unwrap();
    assert_eq!(web.one().method(), "CUSTOM");
}

#[tokio::test]
async fn send_async_applies_request_headers_async() {
    let web = Web::ok();
    let mut request = get(URL);
    request.headers = pairs(&[("Authorization", "Bearer token"), ("Accept", "text/plain")]);
    send(&web, request).await.unwrap();
    let sent = web.one();
    assert_eq!(sent.headers()["authorization"], "Bearer token");
    assert_eq!(sent.headers()["accept"], "text/plain");
}

#[tokio::test]
async fn send_async_rejects_header_values_containing_crlf_before_sending_async() {
    let note = "safe\r\n\r\nDELETE /admin HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
    for (name, value) in [("X-User-Note", note), ("X-Note\r\nX-Other", "safe")] {
        let mut request = get(URL);
        request.headers = pairs(&[(name, value)]);
        let error = refuses(&["https://api.example.test"], request).await;
        assert!(
            !error.contains("DELETE") && !error.contains('\r'),
            "{error}"
        );
    }
}

#[tokio::test]
async fn send_async_rejects_body_content_type_containing_crlf_before_sending_async() {
    let mut request = HttpRequestInfo::new("POST", URL);
    request.body = Some("body".to_owned());
    request.body_content_type = Some("text/plain\r\nX-Injected: yes".to_owned());
    let error = refuses(&["https://api.example.test"], request).await;
    assert!(error.contains("type of the body"), "{error}");
}

#[tokio::test]
async fn send_async_routes_content_headers_to_body_async() {
    let web = Web::ok();
    let mut request = HttpRequestInfo::new("POST", URL);
    request.body = Some("raw".to_owned());
    request.body_content_type = Some("text/plain".to_owned());
    request.headers = pairs(&[("Content-Language", "en-US"), ("Content-Length", "3")]);
    send(&web, request).await.unwrap();
    let sent = web.one();
    assert_eq!(sent.headers()["content-language"], "en-US");
    assert_eq!(sent.headers()["content-type"], "text/plain");
    assert_eq!(sent.body(), "raw");
}

#[tokio::test]
async fn send_async_captures_response_headers_async() {
    let headers = [
        ("X-Request-Id", "request-1"),
        ("Set-Cookie", "a=1"),
        ("Set-Cookie", "b=2"),
        ("Content-Type", "text/plain"),
    ];
    let web = Web::new(move |_| answer(200, &headers, "ok"));
    let got = send(&web, get(URL)).await.unwrap().headers;
    let all = |name: &str| -> Vec<_> {
        let named = got.iter().filter(|(one, _)| one == name);
        named.map(|(_, value)| value.clone()).collect()
    };
    assert_eq!(all("x-request-id"), ["request-1"]);
    assert_eq!(all("set-cookie"), ["a=1", "b=2"]);
    assert_eq!(all("content-type"), ["text/plain"]);
}

#[tokio::test]
async fn send_async_returns_failure_status_without_throwing_async() {
    let web = Web::new(|_| answer(400, &[], "problem"));
    let got = send(&web, get(URL)).await.unwrap();
    assert!(!got.is_success());
    assert_eq!((got.status, got.body.as_str()), (400, "problem"));
}

/// The time runs on while the body comes.
#[tokio::test]
async fn send_async_timeout_cancels_response_body_read_async() {
    let parts = Parts::pending();
    let body = parts.clone();
    let web = Web::new(move |_| streamed(200, &[], &body));
    let mut request = get(URL);
    request.timeout = Some(Duration::from_millis(20));
    let error = send(&web, request).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    assert!(parts.is_closed());
}

/// The length that the server says is no proof.
#[tokio::test]
async fn send_async_rejects_response_body_above_limit_async() {
    for length in [None, Some("1"), Some("10502144")] {
        let count = LIMIT / 8192 + 2;
        let parts = Parts::new(vec![vec![b'x'; 8192]; count]);
        let body = parts.clone();
        let web = Web::new(move |_| {
            let headers: Vec<_> = length
                .map(|one| ("Content-Length", one))
                .into_iter()
                .collect();
            streamed(200, &headers, &body)
        });
        assert!(send(&web, get(URL)).await.is_err());
        assert!(parts.reads() <= LIMIT / 8192 + 1, "{}", parts.reads());
        assert!(parts.is_closed());
    }
}

#[tokio::test]
async fn send_async_accepts_response_body_within_limit_async() {
    for length in [0, LIMIT] {
        let web = Web::new(move |_| answer(200, &[], vec![b'x'; length]));
        assert_eq!(send(&web, get(URL)).await.unwrap().body.len(), length);
    }
}

/// These answers have a length and no body.
#[tokio::test]
async fn send_async_preserves_bodyless_responses_with_large_content_length_async() {
    for (method, status) in [("HEAD", 200), ("GET", 304)] {
        let web = Web::new(move |_| answer(status, &[("Content-Length", "10485761")], ""));
        let got = send(&web, HttpRequestInfo::new(method, URL)).await.unwrap();
        assert_eq!((got.status, got.body.as_str()), (status, ""));
        assert_eq!(got.headers, pairs(&[("content-length", "10485761")]));
    }
}

/// The check and the request see the same path.
#[tokio::test]
async fn send_async_uses_canonical_request_uri_async() {
    let web = Web::ok();
    let request = get("https://api.example.test/public/../admin/private");
    send(&web, request).await.unwrap();
    assert_eq!(web.target(), "/admin/private");
}

/// A client that answers after 101 seconds.
struct Slow;

impl HttpClient for Slow {
    fn send(&self, _: Request<Bytes>) -> BoxFuture<'_, Result<Response<Body>, TransportError>> {
        Box::pin(async {
            tokio::time::sleep(Duration::from_secs(101)).await;
            Ok(answer(200, &[], "late"))
        })
    }
}

/// The time of the request is the only limit. The clock of the test jumps, so this takes no time.
#[tokio::test(start_paused = true)]
async fn send_async_honors_timeout_longer_than_default_client_timeout_async() {
    let handler = DefaultHttpRequestHandler::to_any_server().client(Slow);
    for (seconds, body) in [(180, Some("late")), (100, None)] {
        let mut request = get(URL);
        request.timeout = Some(Duration::from_secs(seconds));
        let got = handler.send(request).await;
        assert_eq!(got.ok().map(|got| got.body).as_deref(), body);
    }
}

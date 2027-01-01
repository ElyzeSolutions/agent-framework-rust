//! The parts for the author of a client: lines, events, the login and the error of a service.
#![cfg(test)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_transport::{
    BearerToken, Body, BoxFuture, CallOptions, Event, EventReader, LineReader, Login, ScopedToken,
    ServiceError, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse, fixed_token, request_id, secret_header, token_from,
};
use http::header::AUTHORIZATION;
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use serde_json::{Value, json};

fn events(parts: &[&[u8]]) -> Vec<(String, String)> {
    let (mut reader, mut events) = (EventReader::default(), Vec::new());
    for part in parts {
        reader.read(part, &mut events).unwrap();
    }
    events.extend(reader.finish());
    let text = |event: Event| (event.name, String::from_utf8(event.data.to_vec()).unwrap());
    events.into_iter().map(text).collect()
}

fn lines(parts: &[&[u8]]) -> Vec<String> {
    let (mut reader, mut lines) = (LineReader::default(), Vec::new());
    let mut add = |line: &[u8]| lines.push(String::from_utf8(line.to_vec()).unwrap());
    for part in parts {
        reader.read(part, &mut add).unwrap();
    }
    reader.finish(&mut add);
    lines
}

#[test]
fn a_body_gives_the_same_events_wherever_the_network_cuts_it() {
    let body = "\u{feff}: hello\r\nevent: a\r\ndata: één\r\ndata:two\r\n\r\ndata\n\nevent: none\n\rdata: [1]\r\rid: 7\ndata: end".as_bytes();
    let expected = [("a", "één\ntwo"), ("", ""), ("", "[1]"), ("", "end")];
    let expected = expected.map(|(name, data)| (name.to_owned(), data.to_owned()));
    assert_eq!(events(&[body]), expected);
    for cut in 0..=body.len() {
        let (first, second) = body.split_at(cut);
        assert_eq!(events(&[first, second]), expected, "cut at {cut}");
    }
    let single: Vec<_> = body.chunks(1).collect();
    assert_eq!(events(&single), expected);
}

#[test]
fn a_body_gives_the_same_lines_wherever_the_network_cuts_it() {
    let body = b"{\"a\":1}\r\n\r\n{\"b\":2}\n{\"c\":3}";
    let expected = ["{\"a\":1}", "", "{\"b\":2}", "{\"c\":3}"];
    for cut in 0..=body.len() {
        let (first, second) = body.split_at(cut);
        assert_eq!(lines(&[first, b"", second]), expected, "cut at {cut}");
    }
}

/// Without a linear reader this test takes minutes.
#[test]
fn an_event_of_many_parts_takes_linear_time() {
    let start = std::time::Instant::now();
    let (mut reader, mut events) = (EventReader::default(), Vec::new());
    reader.read(b"data: ", &mut events).unwrap();
    for _ in 0..200_000 {
        reader.read(&[b'x'; 64], &mut events).unwrap();
    }
    reader.read(b"\n\n", &mut events).unwrap();
    assert_eq!(events[0].data.len(), 200_000 * 64);
    assert!(start.elapsed() < Duration::from_secs(20));
}

/// A service can send without an end, and the process must not fill its memory with that.
#[test]
fn an_open_line_and_an_open_event_have_a_limit() {
    let mut reader = LineReader::default().with_limit(4);
    let mut lines = Vec::new();
    let mut add = |line: &[u8]| lines.push(line.to_vec());
    reader.read(b"1234\n12", &mut add).unwrap();
    reader.read(b"34", &mut add).unwrap();
    let error = reader.read(b"5", &mut add).unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::TooLong);
    assert_eq!(lines, [b"1234"]);

    // One long line, many lines, and a long name.
    for open in [
        "data: 12345",
        "data: 1\ndata: 2\ndata: 3\ndata: 4\n",
        "event: 123\ndata: 12\n",
    ] {
        let mut reader = EventReader::default().with_limit(10);
        let mut events = Vec::new();
        // Each event counts alone.
        reader
            .read(b"data: 1234\n\ndata: 1234\n\n", &mut events)
            .unwrap();
        let body = format!("data: last\n\n{open}");
        let error = reader.read(body.as_bytes(), &mut events).unwrap_err();
        assert_eq!(error.kind(), TransportErrorKind::TooLong, "{open}");
        assert_eq!(events.len(), 3, "{open}");
    }
}

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<HeaderMap>>>);

impl Transport for Seen {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.0.lock().unwrap().push(request.headers);
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), Body::full(""));
        Box::pin(async { Ok(answer) })
    }

    fn server_address(&self) -> Option<&str> {
        Some("example.com")
    }
}

struct NoToken;

impl BearerToken for NoToken {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, Box<dyn std::error::Error + Send + Sync>>> {
        Box::pin(async { Err("signed out".into()) })
    }
}

fn request() -> TransportRequest {
    TransportRequest::new(Method::POST, "chat", "")
}

#[tokio::test]
async fn the_login_adds_headers_and_the_request_wins() {
    let seen = Seen::default();
    let headers = HeaderMap::from_iter([
        ("x-key".parse().unwrap(), secret_header("one").unwrap()),
        ("x-other".parse().unwrap(), HeaderValue::from_static("kept")),
    ]);
    let token: Arc<str> = "secret-token".into();
    let login = Login::new(Arc::new(seen.clone()), headers).with_token(Arc::new(token));
    login.send(request()).await.unwrap();
    let mut own = request();
    own.headers.insert("x-key", HeaderValue::from_static("two"));
    own.headers
        .insert(AUTHORIZATION, HeaderValue::from_static("Basic abc"));
    login.send(own).await.unwrap();

    let seen = seen.0.lock().unwrap();
    assert_eq!(seen[0]["x-key"], "one");
    assert_eq!(seen[0][AUTHORIZATION], "Bearer secret-token");
    let shown = format!("{:?}", seen[0]);
    assert!(
        !shown.contains("secret-token") && !shown.contains("one"),
        "{shown}"
    );
    assert_eq!(seen[1]["x-key"], "two");
    assert_eq!(seen[1]["x-other"], "kept");
    assert_eq!(seen[1][AUTHORIZATION], "Basic abc");
    assert_eq!(login.server_address(), Some("example.com"));
}

#[tokio::test]
async fn a_key_goes_into_each_of_its_headers_or_into_none() {
    let seen = Seen::default();
    let names = ["x-key", "api-key"].map(|name| name.parse().unwrap());
    let login = Login::new(Arc::new(seen.clone()), HeaderMap::new());
    let login = login.with_key(names, fixed_token("secret-key"));
    login.send(request()).await.unwrap();
    let mut own = request();
    own.headers
        .insert("api-key", HeaderValue::from_static("own"));
    login.send(own).await.unwrap();

    let seen = seen.0.lock().unwrap();
    for name in ["x-key", "api-key"] {
        assert_eq!(seen[0][name], "secret-key");
        assert!(seen[0][name].is_sensitive());
    }
    assert_eq!(
        (seen[1].len(), &seen[1]["api-key"]),
        (1, &"own".parse().unwrap())
    );
}

#[tokio::test]
async fn an_empty_token_is_not_sent() {
    let credential = token_from(async || Ok(String::new()));
    let token = ScopedToken::new(Arc::new(credential), "scope");
    let seen = Seen::default();
    let login = Login::new(Arc::new(seen.clone()), HeaderMap::new()).with_token(Arc::new(token));
    let error = login.send(request()).await.unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::Credential);
    assert!(seen.0.lock().unwrap().is_empty());
}

#[test]
fn the_open_options_of_a_call_are_read_or_refused() {
    let read = |options: Value| CallOptions::read(options.as_object().unwrap());
    let options = read(json!({
        "extra_query": {"b": 1, "a": "ü", "c": null, "d": true},
        "extra_headers": {"X-Key": "private"},
        "timeout": 1.5,
        "other": [],
    }));
    let options = options.unwrap();
    let query: Vec<_> = options
        .query
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    assert_eq!(query, [("a", "ü"), ("b", "1"), ("d", "true")]);
    assert_eq!(options.headers["x-key"], "private");
    assert_eq!(options.timeout, Some(Duration::from_millis(1500)));
    assert!(!format!("{options:?}").contains("private"));

    let nothing = read(json!({"extra_query": null, "extra_headers": null, "timeout": null}));
    assert_eq!(nothing.unwrap().query, []);
    for (name, value) in [
        ("extra_query", json!("a=b")),
        ("extra_query", json!({"a": ["private"]})),
        ("extra_headers", json!("private")),
        ("extra_headers", json!({"x-key": "private\nx-other: 1"})),
        ("extra_headers", json!({"x key": "private"})),
        ("extra_headers", json!({"x-key": 1})),
        ("timeout", json!(-1)),
        ("timeout", json!("private")),
    ] {
        let error = read(json!({name: value})).unwrap_err();
        assert!(
            error.starts_with(name) && !error.contains("private"),
            "{error}"
        );
    }
}

#[tokio::test]
async fn without_a_token_nothing_is_sent() {
    let seen = Seen::default();
    let login = Login::new(Arc::new(seen.clone()), HeaderMap::new()).with_token(Arc::new(NoToken));
    let error = login.send(request()).await.unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::Credential);
    assert!(seen.0.lock().unwrap().is_empty());
}

#[test]
fn a_key_with_a_line_break_is_refused_and_not_repeated() {
    let error = secret_header("abc\ndef").unwrap_err();
    assert!(!format!("{error} {error:?}").contains("abc"));
}

#[test]
fn an_error_of_a_service_says_what_to_do_and_hides_headers_and_body() {
    let headers = HeaderMap::from_iter([
        (
            "retry-after".parse().unwrap(),
            HeaderValue::from_static("1.5"),
        ),
        (
            "x-request-id".parse().unwrap(),
            HeaderValue::from_static("r-1"),
        ),
        (
            "set-cookie".parse().unwrap(),
            HeaderValue::from_static("private"),
        ),
    ]);
    let error = ServiceError::new(
        StatusCode::TOO_MANY_REQUESTS,
        headers,
        "{\"a\":\"private\"}",
    )
    .with_code(Some("BUSY".into()))
    .with_message(None);
    assert_eq!(error.to_string(), "HTTP 429: BUSY");
    assert_eq!(error.retry_after(), Some(Duration::from_millis(1500)));
    assert_eq!(error.request_id(), Some("r-1"));
    assert!(!format!("{error:?}").contains("private"));

    let page = "é".repeat(10_000);
    let error = ServiceError::new(StatusCode::BAD_GATEWAY, HeaderMap::new(), page);
    let text = error.with_message(None).to_string();
    assert!(text.starts_with("HTTP 502: é") && text.chars().count() < 600);
}

#[test]
fn an_error_inside_of_an_answer_says_where_it_is() {
    let error = ServiceError::new(None, HeaderMap::new(), "")
        .with_message(Some("No.".into()))
        .with_param(Some("input".into()));
    assert_eq!(
        error.to_string(),
        "the service sent an error: No. (parameter: input)"
    );
    let error = error.with_start("Shop error");
    assert_eq!(error.to_string(), "Shop error: No. (parameter: input)");
}

#[test]
fn the_id_of_a_request_can_be_in_each_usual_header() {
    let mut headers = HeaderMap::new();
    for name in [
        "x-correlation-id",
        "x-amzn-requestid",
        "request-id",
        "x-ms-request-id",
        "apim-request-id",
        "x-request-id",
    ] {
        headers.insert(name, HeaderValue::from_static(name));
        assert_eq!(request_id(&headers), Some(name));
    }
    // An empty header says nothing.
    headers.insert("x-request-id", HeaderValue::from_static(" "));
    let error = ServiceError::new(None, headers, "");
    assert_eq!(error.request_id(), Some("apim-request-id"));
    let error = error.with_request_id(Some("own".into()));
    assert_eq!(error.request_id(), Some("own"));
}

#[test]
fn a_reader_and_an_event_show_no_text() {
    let (mut reader, mut events) = (EventReader::default(), Vec::new());
    let body = b"data: private one\n\ndata: private two\ndata: private";
    reader.read(body, &mut events).unwrap();
    let mut lines = LineReader::default();
    lines.read(b"private", |_| {}).unwrap();
    let shown = format!("{reader:?} {events:?} {lines:?}");
    assert_eq!(events.len(), 1);
    assert!(!shown.contains("private"), "{shown}");
    // Also not as a list of bytes.
    assert!(!shown.contains("112, 114"), "{shown}");
}

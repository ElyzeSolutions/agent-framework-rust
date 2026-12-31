//! What a definition cannot do with HTTP, and what nobody sees.

use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_declarative::{
    DefaultHttpRequestHandler, HttpRequestHandler as _, HttpRequestResult, WorkflowFactory,
};
use agent_framework_testkit::{Logs, in_time};
use serde_json::json;

use crate::support::flow::Flow;
use crate::support::http::{Web, answer, get, pairs};
use crate::support::site::{Reply, Site};

#[tokio::test]
async fn only_an_allowed_server_gets_a_request() {
    let web = Web::ok();
    let handler = DefaultHttpRequestHandler::to(["https://api.test", "http://local.test:8080"]);
    let handler = handler.unwrap().client(web.clone());
    for url in [
        "https://API.test:443/a",
        "http://local.test:8080/",
        "https://api.test?q=1",
    ] {
        in_time(handler.send(get(url))).await.unwrap();
    }
    for url in [
        "http://api.test/a",
        "https://api.test:444/a",
        "https://api.test.evil.test/a",
        "https://api.test@evil.test/a",
        "https://api.test./a",
        "http://local.test/",
        "http://169.254.169.254/",
    ] {
        let error = in_time(handler.send(get(url))).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains("does not allow"), "{url}");
    }
    assert_eq!(web.got().len(), 3);
}

#[test]
fn an_allowed_server_is_only_a_server() {
    for server in [
        "api.test",
        "https://api.test/v1",
        "https://api.test?x",
        "https://me:secret@api.test",
        "https://api.test/#x",
    ] {
        let error = DefaultHttpRequestHandler::to([server]).unwrap_err();
        assert!(!error.to_string().contains("secret"), "{error}");
    }
}

#[tokio::test]
async fn a_secret_is_in_no_text_and_no_log() {
    let logs = Logs::start();
    let mut request = get("https://me:secret@api.test/a?sig=secret");
    request.headers = pairs(&[("Authorization", "secret")]);
    request.query_parameters = pairs(&[("key", "secret")]);
    request.body = Some("secret".to_owned());
    let answer = HttpRequestResult::new(200, "secret").header("Set-Cookie", "secret");
    let shown = format!("{request:?} {answer:?}");
    assert!(shown.contains("Authorization") && shown.contains("https://api.test/a"));
    assert!(!shown.contains("secret"), "{shown}");

    // The server is not there.
    let site = Site::start(|_| None).await;
    let closed = site.url.replace("127.0.0.1", "me:secret@127.0.0.1");
    let action = json!({
        "kind": "HttpRequestAction",
        "url": format!("{closed}/a?sig=secret"),
        "headers": {"Authorization": "secret", "X-Wrong": "secret\nsecret"},
    });
    let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
    let factory = WorkflowFactory::new().http_request_handler(handler);
    let flow = Flow::with(factory, json!({"name": "secrets", "actions": [action]}));
    let error = flow.try_run(json!({})).await.err().unwrap();
    assert!(
        !format!("{error} {error:?}").contains("secret"),
        "{error:?}"
    );
    assert!(!format!("{:?}", logs.lines()).contains("secret"));
}

#[tokio::test]
async fn a_silent_server_ends_with_the_time_of_the_request() {
    let site = Site::start(|_| None).await;
    let action = json!({
        "kind": "HttpRequestAction",
        "url": format!("{}/a?sig=secret", site.url),
        "requestTimeoutInMilliseconds": 40,
    });
    let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
    let factory = WorkflowFactory::new().http_request_handler(handler);
    let flow = Flow::with(factory, json!({"name": "slow", "actions": [action]}));
    let error = flow.try_run(json!({})).await.err().unwrap().to_string();
    let text = format!("HTTP request to '{}/a?***' timed out.", site.url);
    assert!(error.contains(&text), "{error}");
    in_time(site.is_left()).await;
}

#[tokio::test]
async fn the_own_client_reads_compressed_bodies_and_follows_nothing() {
    let site = Site::start(|got| {
        let zipped = [("Content-Encoding", "gzip"), ("Location", "/next")];
        // `gzip` of the text `ok`.
        let body = [
            31, 139, 8, 0, 0, 0, 0, 0, 0, 3, 203, 207, 6, 0, 71, 221, 220, 121, 2, 0, 0, 0,
        ];
        let accepts = got.header("accept-encoding") == Some("gzip, deflate");
        Some(Reply::new(if accepts { 302 } else { 400 }, &zipped, body))
    })
    .await;
    let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
    for timeout in [None, Some(Duration::from_secs(9))] {
        let mut request = get(&site.url);
        request.timeout = timeout;
        let answer = in_time(handler.send(request)).await.unwrap();
        assert_eq!((answer.status, answer.body.as_str()), (302, "ok"));
    }
    assert_eq!(site.paths(), ["/", "/"]);
}

#[tokio::test]
async fn a_body_has_the_character_set_of_its_type() {
    for (kind, body, text) in [
        ("text/plain; charset=ISO-8859-1", &[0xe9][..], "é"),
        ("text/plain; x=1; charset=\"latin1\"", &[0xe9], "é"),
        ("text/plain; charset=utf-8", "é".as_bytes(), "é"),
        ("text/plain", &[b'a', 0xe9], "a\u{fffd}"),
    ] {
        let body = body.to_vec();
        let web = Web::new(move |_| answer(200, &[("Content-Type", kind)], body.clone()));
        let answer = in_time(web.handler().send(get("https://api.test"))).await;
        assert_eq!(answer.unwrap().body, text, "{kind}");
    }
}

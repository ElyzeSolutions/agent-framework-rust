//! The requests to the service.

use agent_framework_contentunderstanding::{
    ContentUnderstandingClient, Operation, ServiceFailure, Source,
};
use agent_framework_testkit::{FakeTransport, HttpReply, in_time};
use agent_framework_transport::TransportErrorKind;
use http::StatusCode;
use serde_json::json;

use crate::support::{PDF, accepted, result, succeeded};

fn client(service: &FakeTransport) -> ContentUnderstandingClient {
    ContentUnderstandingClient::new(service.clone())
}

fn pdf() -> Source {
    Source::Bytes {
        data: PDF.into(),
        media_type: "application/pdf".to_owned(),
    }
}

fn running() -> HttpReply {
    HttpReply::json(&json!({"status": "Running"}))
}

#[tokio::test]
async fn bytes_go_to_the_service_as_they_are() {
    let service = FakeTransport::new().reply(accepted(7));
    let (client, file) = (client(&service), pdf());
    let operation = client.start("my analyzer/x", &file, Some("1-3,5")).await;
    assert_eq!(operation.unwrap(), Operation::new("op7"));
    let sent = &service.sent()[0];
    assert_eq!(
        sent.path,
        "contentunderstanding/analyzers/my%20analyzer%2Fx:analyzeBinary?stringEncoding=codePoint\
         &api-version=2026-06-01-preview&range=1-3%2C5"
    );
    assert_eq!(sent.body, PDF);
    assert_eq!(sent.headers["content-type"], "application/pdf");
}

#[tokio::test(start_paused = true)]
async fn the_client_asks_until_the_result_is_there() {
    let service = FakeTransport::new()
        .reply(HttpReply::json(&json!({"status": "NotStarted"})))
        .reply(running().with_header("retry-after", "7"))
        .reply(HttpReply::status(StatusCode::BAD_GATEWAY, "<html>"))
        .reply(HttpReply::Fail(TransportErrorKind::Interrupted))
        .reply(succeeded(&result("pdf")));
    let client = client(&service).with_api_version("2025-11-01");
    let started = tokio::time::Instant::now();
    let result = client.wait(&Operation::new("op1")).await.unwrap();
    assert_eq!(result.contents.len(), 1);
    assert_eq!(started.elapsed().as_secs(), 3 + 7 + 3 + 3);
    let path = "GET contentunderstanding/analyzerResults/op1?api-version=2025-11-01";
    assert_eq!(service.paths(), [path; 5]);
}

#[tokio::test(start_paused = true)]
async fn a_service_that_is_down_ends_the_wait() {
    let service = FakeTransport::new().otherwise(HttpReply::Fail(TransportErrorKind::Connect));
    client(&service)
        .wait(&Operation::new("op1"))
        .await
        .unwrap_err();
    assert_eq!(service.sent().len(), 11);
}

#[tokio::test(start_paused = true)]
async fn a_busy_service_gets_the_file_again() {
    let busy = HttpReply::status(StatusCode::TOO_MANY_REQUESTS, "");
    let service = FakeTransport::new()
        .reply(busy.clone().with_header("retry-after", "2"))
        .reply(HttpReply::Fail(TransportErrorKind::Connect))
        .reply(accepted(1));
    client(&service).start("a", &pdf(), None).await.unwrap();
    assert_eq!(service.sent().len(), 3);

    // Nobody waits a minute for the start.
    let service = FakeTransport::new().otherwise(busy.with_header("retry-after", "60"));
    client(&service).start("a", &pdf(), None).await.unwrap_err();
    assert_eq!(service.sent().len(), 1);
}

/// The service can work on the file already. A second request would cost money again.
#[tokio::test]
async fn a_broken_connection_does_not_send_the_file_again() {
    let service = FakeTransport::new().otherwise(HttpReply::Fail(TransportErrorKind::Interrupted));
    client(&service).start("a", &pdf(), None).await.unwrap_err();
    assert_eq!(service.sent().len(), 1);
}

#[tokio::test]
async fn an_error_says_what_the_service_said() {
    let long = "word ".repeat(1_000);
    let body =
        json!({"error": {"code": "Invalid\nRequest", "message": format!("Bad\nfile {long}")}});
    let answer = HttpReply::status(StatusCode::BAD_REQUEST, body.to_string());
    let service = FakeTransport::new().reply(answer);
    let error = client(&service).start("a", &pdf(), None).await.unwrap_err();
    let start =
        "Azure Content Understanding answered with the status 400: (InvalidRequest) Bad file word";
    assert!(error.message().starts_with(start), "{error}");
    assert!(error.message().len() < 700);
    let failure = ServiceFailure {
        status: Some(StatusCode::BAD_REQUEST),
        code: Some("InvalidRequest".to_owned()),
    };
    assert_eq!(error.detail(), Some(&failure));
}

/// The query of an address is often the key of the file.
#[tokio::test]
async fn an_error_does_not_show_the_key_of_an_address() {
    let url = "https://files.test/a.pdf?sig=secret";
    let body = json!({"error": {"message": format!("cannot load {url}")}});
    let answer = HttpReply::status(StatusCode::BAD_REQUEST, body.to_string());
    let service = FakeTransport::new().reply(answer);
    let source = Source::Url(url.to_owned());
    let error = client(&service)
        .start("a", &source, None)
        .await
        .unwrap_err();
    let shown = format!("{error} {error:?} {source:?}");
    assert!(!shown.contains("secret"), "{shown}");
    assert!(shown.contains("cannot load"), "{shown}");
}

/// The service loads the file later, so the address can also come with the result. A long message ends in the middle of the key.
#[tokio::test]
async fn a_failed_analysis_does_not_show_the_key_of_an_address() {
    let long = format!("{} https://files.test/a.pdf?sig=secret", "a".repeat(460));
    for text in [
        "cannot load https://files.test/a.pdf?sp=r&sig=secret, try again",
        "cannot load \"https://files.test/a.pdf?sig=secret\" now",
        "cannot load https%3A%2F%2Ffiles.test%2Fa.pdf%3Fsig%3Dsecret now",
        &long,
    ] {
        let failed = json!({"status": "Failed", "error": {"code": "Download", "message": text}});
        let service = FakeTransport::new().reply(HttpReply::json(&failed));
        let error = client(&service).wait(&Operation::new("op1")).await;
        let error = error.unwrap_err();
        assert!(!error.message().contains("sec"), "{error}");
        assert!(error.message().contains("files.test"), "{error}");
    }
}

#[tokio::test]
async fn an_answer_in_another_form_is_an_error() {
    for body in [
        "",
        "no JSON",
        "[]",
        "{}",
        r#"{"status": "Succeeded", "result": {"contents": 1}}"#,
    ] {
        let service = FakeTransport::new().otherwise(HttpReply::status(StatusCode::OK, body));
        let client = client(&service);
        in_time(client.wait(&Operation::new("op1")))
            .await
            .unwrap_err();
        client.start("a", &pdf(), None).await.unwrap_err();
    }
}

/// The id can come from a stored session that somebody changed.
#[tokio::test]
async fn an_id_cannot_lead_to_another_address() {
    let service = FakeTransport::new();
    for id in ["", "..", "a/../../x", "a?b", "a%2f", "ä"] {
        let result = client(&service).wait(&Operation::new(id)).await;
        result.unwrap_err();
    }
    assert_eq!(service.paths(), [""; 0]);
}

#[cfg(feature = "reqwest")]
#[test]
fn a_key_stays_secret() {
    let endpoint = "https://cu.test/";
    let client = ContentUnderstandingClient::with_key(endpoint, "my-secret").unwrap();
    assert!(!format!("{client:?}").contains("my-secret"));
    let error = ContentUnderstandingClient::with_key(endpoint, "my\nsecret").unwrap_err();
    assert!(!format!("{error:?}").contains("secret"));
    ContentUnderstandingClient::with_key("no address", "key").unwrap_err();
}

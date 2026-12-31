//! The connection of a store to a service with JSON.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_transport::{ServiceError, TransportErrorKind};
use agent_framework_types::{Error, ErrorKind};
use agent_framework_vectors::store::http::{Call, JsonService, escape};
use agent_framework_vectors::testing::{Answer, FakeService};
use http::Method;
use http::header::{AUTHORIZATION, HeaderValue};
use serde_json::{Value, json};
use tokio::time::Instant;

fn over(answers: Vec<Answer>) -> (FakeService, JsonService) {
    let service = FakeService::in_order(answers);
    let json = JsonService::new("Fake", Arc::new(service.clone()));
    (service, json)
}

fn get() -> Call {
    Call::new(Method::GET, "things")
}

fn good() -> Answer {
    Answer::Json(200, json!({"ok": true}))
}

#[tokio::test]
async fn names_and_values_stay_in_their_places() {
    let (service, json) = over(vec![good()]);
    let name = "a/b?c=d&e#f%2e ü";
    let call = Call::new(Method::PUT, format!("things/{}", escape(name)))
        .query("first&", name)
        .query("second", 2)
        .header(AUTHORIZATION, HeaderValue::from_static("Key 1"))
        .body(json!([1]));
    assert_eq!(json.send(call).await.unwrap().body, json!({"ok": true}));
    let seen = service.seen().remove(0);
    assert_eq!(seen.parts(), ["things", name]);
    assert_eq!(seen.param("first&"), Some(name));
    assert_eq!(seen.param("second"), Some("2"));
    assert_eq!(seen.header("authorization"), "Key 1");
    assert_eq!(seen.header("content-type"), "application/json");
    assert_eq!(seen.body, json!([1]));
}

#[tokio::test]
async fn an_error_says_no_data_and_keeps_what_the_service_wrote() {
    let (_service, json) = over(vec![Answer::Text(400, "a secret".to_owned())]);
    let error = json.send(get()).await.err().unwrap();
    assert_eq!(error.status(), Some(400));
    let error = Error::from(error);
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(!format!("{error} {error:?}").contains("a secret"));
    let cause = error.downcast_ref::<ServiceError>().unwrap();
    assert_eq!(cause.body.as_ref(), b"a secret");
}

#[tokio::test(start_paused = true)]
async fn a_busy_service_gets_the_request_again() {
    let answers = vec![Answer::Busy(429, 7), Answer::Busy(503, 900), good()];
    let (service, json) = over(answers);
    let start = Instant::now();
    json.with_retries(3).send(get()).await.unwrap();
    // The service can ask for 30 seconds at most.
    assert_eq!(start.elapsed(), Duration::from_secs(37));
    assert_eq!(service.seen().len(), 3);

    let (service, json) = over(vec![Answer::Busy(429, 0)]);
    let error = json
        .clone()
        .with_retries(2)
        .send(get())
        .await
        .err()
        .unwrap();
    assert_eq!((error.status(), service.seen().len()), (Some(429), 3));
    // Without retries, and with another status, there is one request.
    service.forget();
    json.send(get()).await.err().unwrap();
    assert_eq!(service.seen().len(), 1);
    let (service, json) = over(vec![Answer::Json(500, Value::Null)]);
    json.with_retries(2).send(get()).await.err().unwrap();
    assert_eq!(service.seen().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn each_failure_has_its_kind() {
    let limit = Duration::from_secs(3);
    for (answer, kind) in [
        (Answer::Silence, ErrorKind::TimedOut),
        (
            Answer::Broken(TransportErrorKind::TimedOut),
            ErrorKind::TimedOut,
        ),
        (
            Answer::Broken(TransportErrorKind::Connect),
            ErrorKind::Integration,
        ),
        (
            Answer::Broken(TransportErrorKind::Credential),
            ErrorKind::IntegrationInvalidAuth,
        ),
        (
            Answer::Text(401, "no".to_owned()),
            ErrorKind::IntegrationInvalidAuth,
        ),
        (
            Answer::Text(403, "no".to_owned()),
            ErrorKind::IntegrationInvalidAuth,
        ),
        (Answer::Text(500, "no".to_owned()), ErrorKind::Integration),
        (
            Answer::Text(200, "<html>".to_owned()),
            ErrorKind::IntegrationInvalidResponse,
        ),
    ] {
        let (_service, json) = over(vec![answer.clone()]);
        let error = json.with_time_limit(limit).send(get()).await.err().unwrap();
        assert_eq!(Error::from(error).kind(), kind, "{answer:?}");
    }
    // An empty body is no mistake: a service answers a delete like this.
    let (_service, json) = over(vec![Answer::Text(204, String::new())]);
    assert_eq!(json.send(get()).await.unwrap().body, Value::Null);
}

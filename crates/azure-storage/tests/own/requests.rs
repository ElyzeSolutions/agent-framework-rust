//! What the service gets, and what its answers mean.

use agent_framework_agent::SessionStore;
use agent_framework_azure_storage::{BlobCredential, BlobSessionStore};
use agent_framework_core::types::ErrorKind;
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_transport::{ServiceError, TransportErrorKind, token_from};
use http::{Method, StatusCode};
use tokio::time::Instant;

use crate::support::{Service, Trouble, key, refused, session};

const ADDRESS: &str = "https://account.blob.core.windows.net";

fn one() -> agent_framework_agent::SessionKey {
    key("1", &[("agent", "a")])
}

#[tokio::test]
async fn a_write_names_the_version_that_it_replaces() {
    let service = Service::new();
    let store = service.store();
    let own = session("one");
    store.save(&one(), &own).await.unwrap();
    store.save(&one(), &own).await.unwrap();
    let sent = service.transport.sent();
    let [_, container, first, second] = &sent[..] else {
        panic!("a try, the container, and two writes");
    };
    assert_eq!(container.path, "sessions?restype=container");
    assert!(container.headers.get("x-ms-blob-public-access").is_none());
    assert_eq!(container.headers["content-length"], "0");
    assert_eq!(first.headers["if-none-match"], "*");
    assert!(first.headers.get("if-match").is_none());
    assert_eq!(second.headers["if-match"], "\"0x1\"");
    assert!(second.headers.get("if-none-match").is_none());
    assert_eq!(second.headers["x-ms-blob-type"], "BlockBlob");
    assert_eq!(
        second.headers["content-length"],
        second.body.len().to_string().as_str()
    );
    for request in &sent {
        assert_eq!(request.headers["x-ms-version"], "2021-12-02");
        assert!(request.headers.contains_key("user-agent"));
    }
}

#[tokio::test(start_paused = true)]
async fn a_busy_service_gets_the_request_again() {
    let service = Service::new();
    let store = service.store();
    store.save(&one(), &session("one")).await.unwrap();
    let start = Instant::now();
    let busy = refused(503, "ServerBusy").with_header("retry-after", "7");
    service.trouble(Method::GET, Trouble::Before(busy));
    service.trouble(
        Method::GET,
        Trouble::Before(HttpReply::Fail(TransportErrorKind::Connect)),
    );
    service.trouble(Method::GET, Trouble::Before(HttpReply::Silent));
    assert!(store.load(&one()).await.unwrap().is_some());
    assert_eq!(service.count("GET"), 4);
    assert!(start.elapsed().as_secs() >= 107);
}

#[tokio::test(start_paused = true)]
async fn a_service_that_stays_busy_is_an_error() {
    let transport = FakeTransport::new().otherwise(refused(500, "InternalError"));
    let store = BlobSessionStore::over(transport.clone(), "sessions").unwrap();
    let error = store.load(&one()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    assert_eq!(transport.sent().len(), 4);
    // Nobody waits an hour for a store.
    let busy = refused(503, "ServerBusy").with_header("retry-after", "3600");
    let transport = FakeTransport::new().otherwise(busy);
    let store = BlobSessionStore::over(transport.clone(), "sessions").unwrap();
    store.delete(&one()).await.unwrap_err();
    assert_eq!(transport.sent().len(), 1);
}

/// Else a new conversation would start, and its end would look like the whole one.
#[tokio::test]
async fn an_answer_that_is_not_clear_does_not_mean_that_there_is_no_session() {
    let answers = [
        HttpReply::status(StatusCode::NOT_FOUND, "a page of a gateway"),
        refused(403, "AuthorizationFailure"),
        // No version.
        HttpReply::status(StatusCode::OK, "{}"),
        HttpReply::status(StatusCode::OK, "secret text").with_header("etag", "\"0x1\""),
        HttpReply::status(StatusCode::FOUND, ""),
        HttpReply::Fail(TransportErrorKind::Credential),
    ];
    for answer in answers {
        let transport = FakeTransport::new().reply(answer);
        let store = BlobSessionStore::over(transport.clone(), "sessions").unwrap();
        let error = store.load(&one()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);
        assert!(!format!("{error:?}").contains("secret text"));
        assert_eq!(transport.sent().len(), 1);
    }
}

#[tokio::test]
async fn a_refused_write_is_an_error_with_the_code() {
    let service = Service::new();
    service.trouble(Method::PUT, Trouble::Before(refused(412, "LeaseIdMissing")));
    let error = service.store().save(&one(), &session("one")).await;
    let error = error.unwrap_err();
    let cause = std::error::Error::source(&error).unwrap();
    let cause: &ServiceError = cause.downcast_ref().unwrap();
    assert_eq!(cause.code.as_deref(), Some("LeaseIdMissing"));
}

#[test]
fn an_address_or_a_name_that_leads_elsewhere_is_refused() {
    let token = || BlobCredential::token(token_from(|| async { Ok("token".to_owned()) }));
    let key = || BlobCredential::key("account", "a2V5").unwrap();
    assert!(BlobSessionStore::connect(ADDRESS, "sessions", token()).is_ok());
    let emulator = "http://127.0.0.1:10000/devstoreaccount1";
    assert!(BlobSessionStore::connect(emulator, "sessions", key()).is_ok());
    // A token over a connection that everybody can read.
    assert!(BlobSessionStore::connect(emulator, "sessions", token()).is_err());
    for address in [
        "",
        "account",
        "ftp://host",
        "https://host?sv=1",
        "https://u:p@host",
    ] {
        assert!(BlobSessionStore::connect(address, "sessions", key()).is_err());
    }
    for name in [
        "",
        "ab",
        "Upper",
        "a/b",
        "..",
        "a--b",
        "-ab",
        "ab-",
        "a?b",
        &"a".repeat(64),
    ] {
        let end = BlobSessionStore::over(FakeTransport::new(), name);
        assert!(end.is_err(), "{name}");
    }
    let store = BlobSessionStore::over(FakeTransport::new(), "sessions").unwrap();
    for prefix in ["..", "a/../b", "a//b", "./a"] {
        assert!(store.clone().name_prefix(prefix).is_err(), "{prefix}");
    }
}

#[tokio::test]
async fn a_prefix_cannot_change_the_request() {
    let service = Service::new();
    let store = service.store().name_prefix("a b?c#d/%2e%2e").unwrap();
    store.delete(&one()).await.unwrap();
    let paths = service.transport.paths();
    assert!(paths[0].starts_with("DELETE sessions/a%20b%3Fc%23d/%252e%252e/v2/"));
}

#[test]
fn no_text_shows_a_key() {
    let error = BlobCredential::key("account", "not base64!").unwrap_err();
    assert!(!format!("{error:?}").contains("not base64!"));
    let credential = BlobCredential::key("account", "a2V5").unwrap();
    assert_eq!(format!("{credential:?}"), "BlobCredential::Key");
    let store = BlobSessionStore::connect(ADDRESS, "sessions", credential).unwrap();
    let text = format!("{store:?}");
    assert!(
        !text.contains("sessions") && !text.contains("a2V5"),
        "{text}"
    );
}

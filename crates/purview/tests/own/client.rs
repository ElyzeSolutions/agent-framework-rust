//! Values from outside that go into a request.

use std::time::Duration;

use agent_framework_purview::model::ProtectionScopesRequest;
use agent_framework_purview::{PurviewClient, PurviewFailure, PurviewSettings, scopes_key};
use agent_framework_testkit::{FakeTransport, HttpReply};
use serde_json::json;
use uuid::Uuid;

use crate::support::{USER, credential, person};

fn client(service: &FakeTransport) -> PurviewClient {
    let settings = PurviewSettings::new("Test App");
    PurviewClient::with_transport(service.clone(), credential(&person(USER)), &settings)
}

fn scopes(user_id: &str) -> ProtectionScopesRequest {
    ProtectionScopesRequest::new(user_id, "tenant")
}

fn empty() -> FakeTransport {
    FakeTransport::new().otherwise(HttpReply::json(&json!({})))
}

#[tokio::test]
async fn an_id_of_a_person_cannot_change_the_address() {
    for (id, expected) in [
        ("a/../b", "users/a%2F..%2Fb/"),
        ("a?b#c", "users/a%3Fb%23c/"),
        ("%2e%2e", "users/%252e%252e/"),
        ("é b", "users/%C3%A9%20b/"),
    ] {
        let service = empty();
        client(&service)
            .protection_scopes(&scopes(id))
            .await
            .unwrap();
        let path = service.sent().remove(0).path;
        assert!(path.starts_with(expected), "{path}");
        assert_eq!(path.split('/').count(), 5);
    }
    for id in ["", ".", ".."] {
        let service = empty();
        let error = client(&service).protection_scopes(&scopes(id)).await;
        let failure = PurviewFailure::of(&error.unwrap_err());
        assert_eq!(failure, Some(PurviewFailure::Request));
        assert_eq!(service.paths(), Vec::<String>::new());
    }
}

/// The id of a conversation is from outside. It can be too long for a header, or have letters that a header cannot have.
#[tokio::test]
async fn an_id_that_no_header_can_have_gets_a_new_one() {
    for id in ["", "a\r\nX-Other: b", &"a".repeat(10_000)] {
        let service = empty();
        let mut request = scopes(USER);
        request.correlation_id = id.to_owned();
        client(&service).protection_scopes(&request).await.unwrap();
        let headers = &service.sent()[0].headers;
        let sent = headers["client-request-id"].to_str().unwrap();
        assert!(Uuid::parse_str(sent).is_ok(), "{sent}");
        assert!(!headers.contains_key("x-other"));
    }
}

#[tokio::test(start_paused = true)]
async fn a_service_that_never_answers_ends_at_the_time_limit() {
    let service = FakeTransport::new().reply(HttpReply::Silent);
    let start = tokio::time::Instant::now();
    let client = client(&service).with_time_limit(Duration::from_secs(3));
    let error = client.protection_scopes(&scopes(USER)).await.unwrap_err();
    assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::Request));
    assert_eq!(start.elapsed(), Duration::from_secs(3));
}

/// The key of the cache can be in a store that others read.
#[test]
fn the_key_does_not_show_the_person() {
    assert!(!scopes_key(&scopes(USER)).contains(USER));
    assert_ne!(scopes_key(&scopes("a")), scopes_key(&scopes("b")));
}

#[test]
fn debug_shows_no_text_and_no_token() {
    let service = empty();
    let shown = format!("{:?}", client(&service));
    assert!(
        !shown.contains("header.") && !shown.contains(USER),
        "{shown}"
    );
    let content = agent_framework_purview::model::PurviewContent::text("a private text");
    let shown = format!("{content:?}");
    assert!(!shown.contains("private"), "{shown}");
}

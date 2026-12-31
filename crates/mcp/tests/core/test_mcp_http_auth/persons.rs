//! One server object, many persons.

use std::sync::Arc;

use agent_framework_core::Values;
use agent_framework_mcp::McpServer;
use http::HeaderMap;
use serde_json::json;

use super::support::{
    FromValues, Settings, builder, check_sessions, ends, header, in_time, person, record,
    record_later, server, strict_server, tokens, writes,
};
use crate::support::fake::FakeServer;
use crate::support::names;

#[tokio::test]
async fn test_owned_client_does_not_replay_response_cookie_across_principals() {
    let settings = Settings {
        cookie: Some("regression_session=token-a; Path=/; HttpOnly"),
        ..Settings::default()
    };
    let remote = settings.start().await;
    let server = server(&remote);
    record(&server, &person("token-a"), "one").await.unwrap();
    record(&server, &person("token-b"), "two").await.unwrap();
    assert_eq!(tokens(&remote, "tools/call"), ["token-a", "token-b"]);
    for call in remote.seen() {
        assert_eq!(call.header("cookie"), None);
    }
}

#[tokio::test]
async fn test_shared_client_keeps_tools_and_caller_requests_isolated() {
    for (one, two) in [("token-a", "token-b"), ("token-b", "token-a")] {
        let remote = Settings::default().start().await;
        let (first, second) = (server(&remote), server(&remote));
        let (a, b) = (person(one), person(two));
        record(&first, &a, "1").await.unwrap();
        record(&second, &b, "2").await.unwrap();
        record(&first, &a, "3").await.unwrap();
        second.close().await;
        record(&first, &a, "4").await.unwrap();
        first.close().await;
        record(&first, &a, "5").await.unwrap();
        assert_eq!(tokens(&remote, "tools/call"), [one, two, one, one, one]);
        assert_eq!(writes(&remote, one), ["1", "3", "4", "5"]);
        assert_eq!(writes(&remote, two), ["2"]);
        check_sessions(&remote);
    }
}

#[tokio::test]
async fn test_dynamic_headers_reconnect_before_principal_change_and_bind_ambient_requests() {
    let remote = Settings::default().start().await;
    let server = server(&remote);
    let second = person("token-b");
    server.connect(&Values::new()).await.unwrap();
    record(&server, &person("token-a"), "first").await.unwrap();
    record(&server, &second, "second").await.unwrap();
    server.reload(&second).await.unwrap();
    let tools = server.tools(&second, None).await.unwrap();
    assert_eq!(names(&tools), ["record", "token-b-only"]);
    assert_eq!(tokens(&remote, "initialize"), ["token-a", "token-b"]);
    assert_eq!(writes(&remote, "token-a"), ["first"]);
    assert_eq!(writes(&remote, "token-b"), ["second"]);
    // The requests that no call asked for, as `ping` and the lists, have the headers of their person too.
    assert!(!tokens(&remote, "ping").is_empty());
    check_sessions(&remote);
}

#[tokio::test]
async fn test_identity_switch_waits_for_public_discovery_before_teardown() {
    in_time(async {
        let settings = Settings::default();
        let remote = settings.start().await;
        let server = server(&remote);
        let second = person("token-b");
        server.connect(&second).await.unwrap();
        let gate = settings.stop(&["tools/list"]);
        let loading = {
            let server = server.clone();
            tokio::spawn(async move { server.tools(&Values::new(), None).await })
        };
        gate.arrival().await;
        // The second person does not wait for the list of the first one, and does not end it.
        assert_eq!(record(&server, &second, "x").await.unwrap(), "token-b");
        assert!(!loading.is_finished());
        gate.open();
        let tools = loading.await.unwrap().unwrap();
        assert_eq!(names(&tools), ["record", "token-a-only"]);
        assert_eq!(ends(&remote), 0);
    })
    .await;
}

#[tokio::test]
async fn test_run_preparation_reconnects_before_exposing_principal_tools() {
    let remote = Settings::default().start().await;
    let server = server(&remote);
    server.connect(&Values::new()).await.unwrap();
    let tools = server.tools(&person("token-b"), None).await.unwrap();
    assert_eq!(names(&tools), ["record", "token-b-only"]);
    assert_eq!(tokens(&remote, "initialize"), ["token-a", "token-b"]);
}

#[tokio::test]
async fn test_concurrent_callers_use_sessions_bound_to_their_own_headers() {
    let remote = Settings::default().start().await;
    let server = server(&remote);
    let (a, b) = (person("token-a"), person("token-b"));
    let (first, second) = tokio::join!(record(&server, &a, "first"), record(&server, &b, "second"));
    assert_eq!(first.unwrap(), "token-a");
    assert_eq!(second.unwrap(), "token-b");
    assert_eq!(writes(&remote, "token-a"), ["first"]);
    assert_eq!(writes(&remote, "token-b"), ["second"]);
    check_sessions(&remote);
}

#[tokio::test]
async fn test_header_identity_normalizes_names_but_preserves_value_case() {
    let remote = Settings::default().start().await;
    let server = builder(&remote);
    let fixed = HeaderMap::from_iter([header("X-Static", "fixed")]);
    let server = server.headers(fixed).build().unwrap();
    let values = |token: &str, scope: &str| person(token).with_json("scope", json!(scope));
    server.connect(&values("token-a", "red")).await.unwrap();
    let small = values("token-a", "red")
        .with_json("header_name", json!("authorization"))
        .with_json("scope_header_name", json!("x-scope"));
    record(&server, &small, "same").await.unwrap();
    assert_eq!(remote.calls("initialize").len(), 1);
    let calls = [
        ("token-a", "scope-change"),
        ("token-A", "value-case-change"),
    ];
    for (token, marker) in calls {
        let answer = record(&server, &values(token, "blue"), marker).await;
        assert_eq!(answer.unwrap(), token);
    }
    assert_eq!(
        tokens(&remote, "initialize"),
        ["token-a", "token-a", "token-A"]
    );
    assert_eq!(writes(&remote, "token-a"), ["same", "scope-change"]);
    assert_eq!(writes(&remote, "token-A"), ["value-case-change"]);
    for request in remote.seen() {
        assert_eq!(request.header("x-static"), Some("fixed"));
    }
}

#[tokio::test]
async fn test_seeded_connection_kwargs_authenticate_the_handshake() {
    let remote = Settings::default().start().await;
    let server = strict_server(&remote);
    server.connect(&Values::new()).await.unwrap_err();
    assert!(remote.seen().is_empty());
    record(&server, &person("token-a"), "x").await.unwrap();
    assert_eq!(tokens(&remote, "initialize"), ["token-a"]);
}

#[tokio::test]
async fn test_connection_rebinds_to_changed_call_headers_and_clears_kwargs_on_close() {
    let remote = Settings::default().start().await;
    let server = strict_server(&remote);
    server.connect(&person("token-a")).await.unwrap();
    record(&server, &person("token-c"), "x").await.unwrap();
    server.close().await;
    assert_eq!(tokens(&remote, "initialize"), ["token-a", "token-c"]);
    assert_eq!(tokens(&remote, "tools/call"), ["token-c"]);
    check_sessions(&remote);
    // Nothing keeps the token: a use without one fails before any request.
    let before = remote.seen().len();
    server.connect(&Values::new()).await.unwrap_err();
    assert_eq!(remote.seen().len(), before);
}

#[tokio::test]
async fn test_standalone_static_header_provider_authenticates_without_a_run() {
    let remote = Settings::default().start().await;
    let server = McpServer::http("standalone", remote.url());
    let headers = HeaderMap::from_iter([header("authorization", "token-a")]);
    let server = server.headers(headers).build().unwrap();
    record(&server, &Values::new(), "x").await.unwrap();
    for request in remote.seen() {
        assert_eq!(request.header("authorization"), Some("token-a"));
    }
}

#[tokio::test]
async fn test_seeded_kwargs_missing_the_providers_key_fails_the_handshake() {
    let remote = Settings::default().start().await;
    let values = Values::new().with_json("typo_credential", json!("token-a"));
    let error = strict_server(&remote).connect(&values).await.unwrap_err();
    assert!(error.message().contains("'credential'"), "{error}");
    assert!(remote.seen().is_empty());
}

#[tokio::test]
async fn test_run_supplying_no_kwargs_still_fails_a_kwargs_dependent_provider() {
    let remote = Settings::default().start().await;
    let tools = strict_server(&remote).tools(&Values::new(), None).await;
    let error = tools.unwrap_err();
    assert!(error.message().contains("'credential'"), "{error}");
    assert!(remote.seen().is_empty());
}

#[tokio::test]
async fn test_a_second_run_cannot_replace_an_unconnected_claim() {
    in_time(async {
        let settings = Settings::default();
        let gate = settings.stop(&["initialize"]);
        let remote = settings.start().await;
        let server = strict_server(&remote);
        let first = record_later(&server, person("token-a"), "first");
        gate.arrival().await;
        let second = record_later(&server, person("token-b"), "second");
        gate.arrival().await;
        gate.open();
        assert_eq!(first.await.unwrap().unwrap(), "token-a");
        assert_eq!(second.await.unwrap().unwrap(), "token-b");
        check_sessions(&remote);
    })
    .await;
}

#[tokio::test]
async fn test_connected_run_defers_missing_per_call_header_until_invocation() {
    let remote = Settings::default().start().await;
    let server = strict_server(&remote);
    server.connect(&person("token-a")).await.unwrap();
    // A run without the token has no tools. Python shows it the tools of the person before.
    let other = Values::new().with_json("unrelated", json!("value"));
    server.tools(&other, None).await.unwrap_err();
    assert!(server.is_connected(&person("token-a")).await.unwrap());
    let answer = record(&server, &person("token-b"), "x").await;
    assert_eq!(answer.unwrap(), "token-b");
    assert_eq!(tokens(&remote, "initialize"), ["token-a", "token-b"]);
    let call = remote.calls("tools/call").remove(0);
    assert_eq!(call.header("mcp-session-id"), Some("session-token-b"));
}

#[tokio::test]
async fn test_caller_supplied_session_rejects_header_identity_changes() {
    // A connection of the program has the headers of one person. So the mistake shows when the program builds the server.
    let fake = FakeServer::new();
    let credentials = Arc::new(FromValues::default());
    let borrowed = fake.over_given_link().credentials(credentials);
    let error = borrowed.build().unwrap_err();
    let text = "Headers and credentials need";
    assert!(error.message().contains(text), "{error}");
}

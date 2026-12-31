use std::sync::Arc;

use agent_framework_azurefunctions::{AppSettings, HttpReply, HttpRequest};
use agent_framework_durable::HistoryMode;
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use super::{json_request, request};
use crate::host::{Echo, Host, app_with};

const SESSION: &str = "x-ms-session-id";

fn body(reply: &HttpReply) -> Value {
    assert_eq!(reply.content_type, "application/json");
    serde_json::from_str(&reply.body).unwrap()
}

/// A text without waiting for the answer.
fn plain(text: &str) -> HttpRequest {
    request()
        .with_header("x-ms-wait-for-response", "false")
        .with_body(text.to_owned())
}

fn plain_with_json_answer() -> HttpRequest {
    plain("Plain text via HTTP").with_header("Accept", "application/json")
}

#[tokio::test]
async fn test_http_run_accepts_plain_text() {
    let host = Host::of(Echo::named("HttpAgent"));

    let reply = host.run("HttpAgent", &plain("Plain text via HTTP")).await;

    assert_eq!(reply.status, 202);
    assert_eq!(reply.content_type, "text/plain");
    assert!(reply.header(SESSION).is_some());
    assert_eq!(reply.body, "Agent request accepted");
    let sent = host.signal().input.unwrap();
    assert_eq!(sent["message"], "Plain text via HTTP");
    assert_eq!(sent["role"], "user");
    assert_eq!(sent.get("session_id"), None);
    assert_eq!(sent.get("thread_id"), None);
}

#[tokio::test]
async fn test_http_run_success_includes_camel_case_message_count() {
    // The agent has no memory of its own, so the entity keeps the conversation.
    let settings = AppSettings {
        configure: Some(Arc::new(|agent| agent.with_history(HistoryMode::Replay))),
        ..AppSettings::default()
    };
    let host = Host::new(app_with(settings, [Echo::named("HttpAgent")]));

    let reply = host
        .run("HttpAgent", &json_request(&json!({"message": "Hello"})))
        .await;

    assert_eq!(reply.status, 200);
    let body = body(&reply);
    assert_eq!(body["response"], "echo: Hello");
    assert_eq!(body["messageCount"], 2);
    assert_eq!(body["message_count"], body["messageCount"]);
}

#[tokio::test]
async fn test_http_run_accept_header_returns_json() {
    let host = Host::of(Echo::named("HttpAgentJson"));

    let reply = host.run("HttpAgentJson", &plain_with_json_answer()).await;

    assert_eq!(reply.status, 202);
    assert_eq!(reply.header(SESSION), None);
    assert_eq!(reply.header("Deprecation"), None);
    let body = body(&reply);
    assert_eq!(body["status"], "accepted");
    assert_ne!(body["sessionId"].as_str().unwrap(), "");
    assert_eq!(body["session_id"], body["sessionId"]);
    assert_eq!(body["correlation_id"], body["correlationId"]);
    assert_eq!(body.get("thread_id"), None);
}

#[tokio::test]
async fn test_http_run_round_trips_explicit_session_id() {
    let logs = Logs::start();
    let host = Host::of(Echo::named("HttpAgentEcho"));
    let request = plain_with_json_answer().with_query("thread_id", "caller-key-1");

    let reply = host.run("HttpAgentEcho", &request).await;

    assert_eq!(reply.status, 202);
    assert_eq!(reply.header("Deprecation"), Some("@1789430400"));
    let link = reply.header("Link").unwrap();
    assert!(link.contains("http-api-camelcase-migration.md"), "{link}");
    let warning = reply.header("Warning").unwrap();
    assert!(warning.contains("Deprecated agent HTTP field names"));
    let warnings = logs.warnings().join("\n");
    assert!(warnings.contains("Deprecated agent HTTP field names were used"));
    let body = body(&reply);
    assert_eq!(body["sessionId"], "caller-key-1");
    assert_eq!(body["session_id"], "caller-key-1");
    assert_eq!(body.get("thread_id"), None);
    assert_eq!(host.signal().entity.key(), "caller-key-1");
}

#[tokio::test]
async fn test_http_run_rejects_conflicting_session_identifiers() {
    let host = Host::of(Echo::named("HttpAgentConflict"));
    let request = plain_with_json_answer()
        .with_query("sessionId", "one")
        .with_query("thread_id", "two");

    let reply = host.run("HttpAgentConflict", &request).await;

    assert_eq!(reply.status, 400);
    assert_eq!(reply.header("Deprecation"), Some("@1789430400"));
    assert!(reply.body.contains("Conflicting session identifiers"));
    assert!(host.signals().is_empty());
}

#[tokio::test]
async fn test_http_run_alias_pairs_dispatch_only_when_consistent() {
    let same = json!({"sessionId": "same", "session_id": "same"});
    let same_wait = json!({
        "sessionId": "same", "session_id": "same", "waitForResponse": false, "wait_for_response": false,
    });
    let query = |pairs: &[(&str, &str)]| {
        let pairs = pairs.iter();
        let pairs = pairs.map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
        pairs.collect::<Vec<_>>()
    };
    let cases = [
        (
            query(&[
                ("sessionId", "same"),
                ("session_id", "same"),
                ("waitForResponse", "false"),
                ("wait_for_response", "false"),
            ]),
            same,
            202,
        ),
        (query(&[]), same_wait, 202),
        (
            query(&[("sessionId", "same"), ("waitForResponse", "false")]),
            json!({"session_id": "same"}),
            202,
        ),
        (
            query(&[("sessionId", "one"), ("session_id", "two")]),
            json!({}),
            400,
        ),
        (
            query(&[("sessionId", "one")]),
            json!({"session_id": "two"}),
            400,
        ),
        (
            query(&[("waitForResponse", "true"), ("wait_for_response", "false")]),
            json!({}),
            400,
        ),
        (
            query(&[]),
            json!({"waitForResponse": true, "wait_for_response": false}),
            400,
        ),
    ];
    for (query, mut fields, status) in cases {
        let host = Host::of(Echo::named("AliasAgent"));
        fields["message"] = "hello".into();
        let request = json_request(&fields).with_header("Accept", "application/json");
        let request = query.into_iter().fold(request, |request, (name, value)| {
            request.with_query(name, value)
        });

        let reply = host.run("AliasAgent", &request).await;

        assert_eq!(reply.status, status, "{fields}");
        assert_eq!(reply.header("Deprecation"), Some("@1789430400"));
        assert_eq!(host.reads(), 0);
        if status == 202 {
            let body = body(&reply);
            assert_eq!(body["sessionId"], "same");
            assert_eq!(body["session_id"], "same");
            assert_eq!(body["correlationId"], body["correlation_id"]);
            assert_eq!(host.signal().entity.key(), "same");
        } else {
            assert!(host.signals().is_empty());
        }
    }
}

#[tokio::test]
async fn test_http_run_rejects_a_session_key_durabletask_cannot_address() {
    let host = Host::of(Echo::named("HttpAgentAt"));
    let request = plain_with_json_answer().with_query("session_id", "user@example.com");

    let reply = host.run("HttpAgentAt", &request).await;

    assert_eq!(reply.status, 400);
    let text = reply.body;
    assert!(
        text.contains("Invalid session ID") && text.contains('@'),
        "{text}"
    );
    assert!(host.signals().is_empty());
}

#[tokio::test]
async fn test_http_run_rejects_empty_message() {
    let host = Host::of(Echo::named("HttpAgentEmpty"));

    let reply = host.run("HttpAgentEmpty", &plain("   ")).await;

    assert_eq!(reply.status, 400);
    assert_eq!(reply.content_type, "text/plain");
    assert!(reply.header(SESSION).is_some());
    assert_eq!(reply.body, "Message is required");
    assert!(host.signals().is_empty());
}

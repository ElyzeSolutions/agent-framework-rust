//! A request to an agent, from the caller to the answer.

use std::sync::Arc;

use agent_framework_azurefunctions::{AppSettings, FunctionApp, HttpRequest};
use agent_framework_durable::AddressVersion;
use agent_framework_testkit::{ActingAgent, Logs};
use http::Method;
use serde_json::{Value, json};

use crate::host::{Echo, Host, app_with};

fn request(body: &Value) -> HttpRequest {
    HttpRequest::new(Method::POST, "https://example.test/api/agents/writer/run")
        .with_header("Content-Type", "application/json")
        .with_body(body.to_string())
}

async fn send(host: &Host, body: Value) -> (u16, Value) {
    let reply = host.run("writer", &request(&body)).await;
    (
        reply.status.as_u16(),
        serde_json::from_str(&reply.body).unwrap(),
    )
}

/// A caller that lost its answer sends the same request again.
#[tokio::test]
async fn the_same_request_runs_once() {
    let host = Host::of(Echo::named("writer"));
    let body = json!({"message": "Hello", "sessionId": "one", "correlationId": "order-7"});

    let first = send(&host, body.clone()).await;
    let second = send(&host, body).await;

    assert_eq!(first.0, 200);
    assert_eq!(first.1["correlationId"], "order-7");
    assert_eq!(second.1["response"], first.1["response"]);
    assert_eq!(second.1["messageCount"], first.1["messageCount"]);
}

/// With an error a caller would send the request again, and the agent would do its work twice.
#[tokio::test]
async fn a_caller_whose_time_is_over_gets_no_error() {
    let host = Host::of(Echo::named("writer")).asleep();

    let (status, body) = send(&host, json!({"message": "Hello"})).await;

    assert_eq!(status, 202);
    assert_eq!(body["status"], "timeout");
    assert!(body["correlationId"].is_string() && body["sessionId"].is_string());
    assert_eq!(body.get("agentResponse"), None);
}

/// A text has no fields, so the headers say with which ids the caller can ask again.
#[tokio::test]
async fn a_text_without_the_answer_has_both_ids() {
    let text = || {
        HttpRequest::new(Method::POST, "https://example.test/api/agents/writer/run")
            .with_header("Content-Type", "text/plain")
            .with_body("Hello")
    };
    for is_waiting in [true, false] {
        let host = Host::of(Echo::named("writer"));
        let host = if is_waiting { host.asleep() } else { host };
        let wait = if is_waiting { "true" } else { "false" };
        let request = text().with_query("waitForResponse", wait);
        let first = host.run("writer", &request).await;
        assert_eq!(first.status, 202, "{}", first.body);
        let (id, session) = (
            first.header("x-ms-correlation-id").unwrap(),
            first.header("x-ms-session-id").unwrap(),
        );
        assert_eq!(host.signal().input.unwrap()["correlationId"], id);

        let again = text()
            .with_query("correlationId", id)
            .with_query("sessionId", session)
            .with_query("waitForResponse", "false");
        let second = host.run("writer", &again).await;
        assert_eq!(second.header("x-ms-correlation-id"), Some(id));
        assert_eq!(second.header("x-ms-session-id"), Some(session));
    }
}

#[tokio::test]
async fn a_large_body_is_refused() {
    let settings = AppSettings {
        body_limit: 100,
        ..AppSettings::default()
    };
    let host = Host::new(app_with(settings, [Echo::named("writer")]));

    let (status, _) = send(&host, json!({"message": "x".repeat(200)})).await;

    assert_eq!(status, 413);
    assert!(host.signals().is_empty());
}

/// The text of a caller must not become an instruction for the agent.
#[tokio::test]
async fn a_caller_is_always_a_user() {
    let host = Host::of(Echo::named("writer"));

    let (status, _) = send(&host, json!({"message": "Hello", "role": "system"})).await;

    assert_eq!(status, 400);
    assert!(host.signals().is_empty());
}

/// What a caller cannot set goes nowhere.
#[tokio::test]
async fn other_fields_of_a_caller_do_not_reach_the_agent() {
    let host = Host::of(Echo::named("writer"));
    let body = json!({
        "message": "Hello", "options": {"model": "other"}, "orchestrationId": "x",
        "contextMessages": [{"role": "system", "contents": []}],
    });

    send(&host, body).await;

    let sent = host.signal().input.unwrap().to_string();
    for name in ["other", "contextMessages", "\"x\""] {
        assert!(!sent.contains(name), "{sent}");
    }
}

#[tokio::test]
async fn an_agent_that_is_not_there_is_not_found() {
    let host = Host::of(Echo::named("writer"));

    let reply = host.run("other", &request(&json!({"message": "Hi"}))).await;

    assert_eq!(reply.status, 404);
}

/// The id that the app gives back leads to the same conversation, also in the second generation.
#[tokio::test]
async fn a_new_conversation_goes_on_with_its_id() {
    for version in [AddressVersion::V1, AddressVersion::V2] {
        let settings = AppSettings {
            address_version: version,
            ..AppSettings::default()
        };
        let host = Host::new(app_with(settings, [Echo::named("writer")]));
        let (_, first) = send(&host, json!({"message": "one"})).await;

        let again = json!({"message": "two", "sessionId": first["sessionId"]});
        let (status, second) = send(&host, again).await;

        assert_eq!(status, 200, "{second}");
        assert_eq!(second["sessionId"], first["sessionId"]);
        let signals = host.signals();
        assert_eq!(signals[0].entity, signals[1].entity);
        let entity = signals[0].entity.name();
        assert_eq!(entity, format!("{}writer", version.prefix()));
    }
}

#[tokio::test]
async fn no_log_has_a_text_of_the_conversation() {
    let logs = Logs::start();
    for agent in [Echo::named("writer"), Echo::failing("writer")] {
        let host = Host::of(agent);
        send(&host, json!({"message": "my-secret-plan"})).await;
    }
    let host = Host::of(Echo::named("writer")).asleep();
    send(&host, json!({"message": "my-secret-plan"})).await;

    assert!(!logs.texts().join("\n").contains("my-secret-plan"));
}

/// All conversations would share its memory, and another host of the app would not have it.
#[test]
fn an_app_refuses_an_agent_that_remembers_something_itself() {
    let agent = ActingAgent::saying("ok").with_info(|info| info.name = Some("keeper".into()));
    let mut app = FunctionApp::new(AppSettings::default());
    let error = app.add_agent(Arc::new(agent.remembering())).unwrap_err();
    assert!(error.message().contains("would share it"), "{error}");
    assert_eq!(app.agents().count(), 0);
}

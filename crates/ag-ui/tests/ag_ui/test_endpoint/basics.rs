//! Requests and their events.

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, Endpoint, PredictState};
use agent_framework_core::Tool;
use agent_framework_testkit::{FakeClient, tool};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request as Asked;
use axum::middleware::{Next, from_fn};
use axum::response::IntoResponse as _;
use http::Request;

use crate::support::*;

/// `Agent(client=build_chat_client(text))`
fn simple(text: &str) -> AgUiAgent {
    screen(&FakeClient::new([says(text), says(text)]), NO_TOOLS)
}

#[tokio::test]
async fn test_add_endpoint_with_agent_protocol() {
    let agent = AgUiAgent::new(Stub::new(&updates(&[said("Hi")])));
    let answer = send(&endpoint(agent), &user("Hello")).await;
    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
}

#[tokio::test]
async fn test_add_endpoint_with_wrapped_agent() {
    let answer = send(&endpoint(simple("Hi")), &user("Hello")).await;
    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
}

fn guard() -> Tool {
    tool("server_guard", &[], |_| "server guard executed".to_owned())
}

/// The client says that it has the tool `server_guard` too.
fn with_client_guard(text: &str) -> Value {
    let mut input = user_in("first-thread", text);
    let parameters = json!({"type": "object", "properties": {}});
    input["tools"] =
        json!([{"name": "server_guard", "description": "Of the client", "parameters": parameters}]);
    input
}

#[tokio::test]
async fn test_endpoint_failed_client_tool_collision_does_not_affect_next_request() {
    let guard = guard();
    let client = FakeClient::new([
        calls("server_guard", "call-server-guard", json!({})),
        says("Done."),
    ]);
    let endpoint = endpoint(screen(&client, guard.clone()));

    let events = ask_endpoint(
        &endpoint,
        &with_client_guard("Declare a colliding client tool"),
    )
    .await;
    has_type(&events, "RUN_ERROR");

    let events = ask_endpoint(&endpoint, &user_in("victim-thread", "Run the server guard")).await;
    no_error(&events);
    assert_eq!(guard.call_count(), 1);
    assert!(has(
        each(&of_type(&events, "TEXT_MESSAGE_CONTENT"), "delta"),
        "Done."
    ));
}

/// Python then gives the agent a tool of the same name. A Rust agent cannot change, so the test looks at what the model gets.
#[tokio::test]
async fn test_endpoint_client_tools_do_not_persist_into_next_request() {
    let client = FakeClient::new([says("Client tools accepted."), says("No tools.")]);
    let endpoint = endpoint(screen(&client, NO_TOOLS));
    no_error(&ask_endpoint(&endpoint, &with_client_guard("Use a client tool")).await);
    no_error(&ask_endpoint(&endpoint, &user_in("second-thread", "Run the server guard")).await);
    let sent: Vec<_> = client
        .requests()
        .iter()
        .map(|request| request.options.tools.len())
        .collect();
    assert_eq!(sent, [1, 0]);
}

#[tokio::test]
async fn test_endpoint_with_state_schema() {
    let options = with_fields(&[("document", "string")]);
    let client = FakeClient::new([says("Hi")]);
    let endpoint = endpoint(screen_with(&client, NO_TOOLS, options));
    let mut input = user("Hello");
    input["state"] = json!({"document": ""});
    no_error(&ask_endpoint(&endpoint, &input).await);
}

#[tokio::test]
async fn test_endpoint_with_default_state_seed() {
    let client = FakeClient::new([says("Hi")]);
    let agent = screen_with(&client, NO_TOOLS, with_fields(&[("proverbs", "array")]));
    let state = json!({"proverbs": ["Keep the original."]});
    let endpoint = open_to(agent, SCOPE)
        .default_state(object(&state))
        .build()
        .unwrap();
    let events = ask_endpoint(&endpoint, &user("Hello")).await;
    assert_eq!(first(&events, "STATE_SNAPSHOT")["snapshot"], state);
}

#[tokio::test]
async fn test_endpoint_with_predict_state_config() {
    let options = AgUiOptions::new().predict(PredictState::new("document", "write_doc", "content"));
    let client = FakeClient::new([says("Hi")]);
    let events = ask_endpoint(
        &endpoint(screen_with(&client, NO_TOOLS, options)),
        &user("Hello"),
    )
    .await;
    sound(&events);
    assert_eq!(items(&custom(&events, "PredictState")).count(), 1);
}

#[tokio::test]
async fn test_endpoint_request_logging() {
    let input = json!({
        "messages": [{"role": "user", "content": "Test"}],
        "run_id": "run-123",
        "thread_id": "thread-456",
    });
    let events = ask_endpoint(&endpoint(simple("Hi")), &input).await;
    assert_eq!(first(&events, "RUN_STARTED")["runId"], "run-123");
    assert_eq!(first(&events, "RUN_STARTED")["threadId"], "thread-456");
}

#[tokio::test]
async fn test_endpoint_event_streaming() {
    let events = ask_endpoint(&endpoint(simple("Streamed response")), &user("Hello")).await;
    in_order(
        &events,
        &["RUN_STARTED", "TEXT_MESSAGE_CONTENT", "RUN_FINISHED"],
    );
}

#[tokio::test]
async fn test_endpoint_error_handling() {
    let answer = send_raw(&endpoint(simple("Hi")), request("invalid json")).await;
    assert_eq!(answer.status, 422);
}

/// `client.post(path, json=body)` with a router of `axum`.
async fn send_to(app: &Router, path: &str) -> (u16, String) {
    let request = Request::post(path).header("content-type", "application/json");
    let request = request.body(Body::from(user("Hi").to_string())).unwrap();
    let mut app = app.clone();
    let answer = tower_service::Service::call(&mut app, request)
        .await
        .unwrap();
    let status = answer.status().as_u16();
    let body = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

fn route(endpoint: &Endpoint) -> axum::routing::MethodRouter {
    endpoint.route()
}

#[tokio::test]
async fn test_endpoint_multiple_paths() {
    let app = Router::new()
        .route("/agent1", route(&endpoint(simple("Response 1"))))
        .route("/agent2", route(&endpoint(simple("Response 2"))));
    for (path, text) in [("/agent1", "Response 1"), ("/agent2", "Response 2")] {
        let (status, body) = send_to(&app, path).await;
        assert_eq!(status, 200);
        assert!(body.contains(text));
    }
}

#[tokio::test]
async fn test_endpoint_default_path() {
    let app = Router::new().route("/", route(&endpoint(simple("Hi"))));
    assert_eq!(send_to(&app, "/").await.0, 200);
    assert_eq!(send_to(&app, "/other").await.0, 404);
}

/// Two layers of the program stand before the agent. Each one can see the request, and the second one can refuse it.
#[tokio::test]
async fn test_endpoint_with_multiple_dependencies() {
    for is_member in [true, false] {
        let ran = Ran::new();
        let (first, second) = (ran.clone(), ran.clone());
        let agent = Acting::new({
            let ran = ran.clone();
            move |_, _| {
                ran.log("agent");
                async { Ok(()) }
            }
        });
        let app = Router::new()
            .route("/multi-deps", route(&endpoint(AgUiAgent::new(agent))))
            .layer(from_fn(move |request: Asked, next: Next| {
                second.log("second");
                async move {
                    if is_member {
                        return next.run(request).await;
                    }
                    http::StatusCode::FORBIDDEN.into_response()
                }
            }))
            .layer(from_fn(move |request: Asked, next: Next| {
                first.log("first");
                next.run(request)
            }));
        let (status, _) = send_to(&app, "/multi-deps").await;
        if is_member {
            assert_eq!(status, 200);
            assert_eq!(ran.all(), ["first", "second", "agent"]);
        } else {
            assert_eq!(status, 403);
            assert_eq!(ran.all(), ["first", "second"]);
        }
    }
}

#[tokio::test]
async fn test_endpoint_response_headers() {
    let answer = send(&endpoint(simple("Hi")), &user("Test")).await;
    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(answer.header("cache-control"), "no-cache");
}

#[tokio::test]
async fn test_endpoint_empty_messages() {
    let client = FakeClient::new([says("Should not run")]);
    let events = ask_endpoint(
        &endpoint(screen(&client, NO_TOOLS)),
        &json!({"messages": []}),
    )
    .await;
    assert!(client.requests().is_empty());
    exactly(&events, &["RUN_STARTED", "RUN_FINISHED"]);
}

#[tokio::test]
async fn test_endpoint_complex_input() {
    let input = json!({
        "messages": [
            {"role": "user", "content": "First message", "id": "msg-1"},
            {"role": "assistant", "content": "Response", "id": "msg-2"},
            {"role": "user", "content": "Follow-up", "id": "msg-3"},
        ],
        "run_id": "complex-run-123",
        "thread_id": "complex-thread-456",
        "state": {"custom_field": "value"},
    });
    sound(&ask_endpoint(&endpoint(simple("Hi")), &input).await);
}

#[tokio::test]
async fn test_endpoint_missing_required_field() {
    let answer = send(&endpoint(simple("Hi")), &json!({"run_id": "test-123"})).await;
    assert_eq!(answer.status, 422);
    assert!(is_filled(&answer.json()["detail"]));
}

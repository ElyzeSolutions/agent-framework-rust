//! The settings of a server.

use std::sync::Arc;

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::server::{RequestHandler as _, ServiceParams};
use agent_framework_a2a::{A2AExecutor, A2AServer, A2AServerBuilder, Answers};

use crate::a2a_agent_handler_tests::{hello, message, try_send};
use crate::fake_agent::{FakeAgent, part};
use crate::isolation_key_scoped_task_store_tests::Spy;
use crate::remote::{done, task};

fn server(agent: &FakeAgent) -> A2AServerBuilder {
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    A2AServer::builder(executor).answers(Answers::Messages)
}

fn text_only(agent: &FakeAgent) -> A2AServer {
    let capabilities = AgentCapabilities {
        streaming: Some(false),
        ..AgentCapabilities::default()
    };
    let server = server(agent).capabilities(capabilities);
    server.input_modes(["text/plain"]).build()
}

fn image() -> SendMessageRequest {
    let mut request = hello();
    let mut part = Part::raw(vec![1, 2, 3]);
    part.media_type = Some("image/png".to_owned());
    request.message.parts = vec![part];
    request
}

#[tokio::test]
async fn add_a2a_server_with_server_options_rejects_unsupported_requests_async() {
    let agent = FakeAgent::saying("Test response");
    let server = text_only(&agent);
    let error = try_send(&server, hello(), true).await.unwrap_err();
    assert_eq!(error.code, error_code::UNSUPPORTED_OPERATION);
    let error = try_send(&server, image(), false).await.unwrap_err();
    assert_eq!(error.code, error_code::CONTENT_TYPE_NOT_SUPPORTED);
    assert_eq!(agent.requests().len(), 0);
}

#[tokio::test]
async fn add_a2a_server_with_server_options_does_not_change_other_registrations_defaults_async() {
    let agent = FakeAgent::saying("Test response");
    let (text_only, default) = (text_only(&agent), server(&agent).build());
    let items = try_send(&text_only, hello(), false).await.unwrap();
    assert_eq!(message(&items).parts, [Part::text("Test response")]);
    let items = try_send(&default, image(), true).await.unwrap();
    assert_eq!(message(&items).parts, [Part::text("Test response")]);
}

#[tokio::test]
async fn add_a2a_server_with_new_request_returns_aggregated_message_async() {
    for is_streamed in [false, true] {
        for returns in [false, true] {
            let chunks = vec![part(Some("m1"), "chunk 1"), part(Some("m1"), "chunk 2")];
            let server = server(&FakeAgent::streaming(chunks)).build();
            let mut request = hello();
            request.configuration = Some(SendMessageConfiguration {
                accepted_output_modes: None,
                task_push_notification_config: None,
                history_length: None,
                return_immediately: Some(returns),
            });
            let items = try_send(&server, request, is_streamed).await.unwrap();
            assert_eq!(message(&items).parts, [Part::text("chunk 1chunk 2")]);
        }
    }
}

#[tokio::test]
async fn add_a2a_server_with_empty_agent_response_returns_empty_message_async() {
    let server = server(&FakeAgent::streaming(Vec::new())).build();
    let items = try_send(&server, hello(), false).await.unwrap();
    assert_eq!(message(&items).parts.len(), 0);
}

#[tokio::test]
async fn add_a2a_server_with_isolation_key_provider_task_store_receives_scoped_ids_async() {
    use agent_framework_a2a::server::TaskStore as _;
    let spy = Spy::default();
    spy.create(Task {
        id: "alice::task-1".to_owned(),
        ..task("", "alice::ctx-1", TaskState::Completed)
    })
    .await
    .unwrap();
    // A task of another caller with the same id.
    let other = Task {
        context_id: "bob::ctx-1".to_owned(),
        ..done("bob::task-1", &[("a", "secret of Bob")])
    };
    spy.create(other).await.unwrap();
    spy.seen();
    let agent = FakeAgent::saying("Hi");
    let server = server(&agent)
        .answers(Answers::Tasks)
        .task_store(Arc::new(spy.clone()))
        .isolate_by(|_| Ok("alice".to_owned()))
        .build();
    let request = GetTaskRequest {
        id: "task-1".to_owned(),
        history_length: None,
        tenant: None,
    };
    let found = server
        .get_task(&ServiceParams::new(), request)
        .await
        .unwrap();
    assert_eq!(spy.seen(), ["alice::task-1"]);
    assert_eq!((&*found.id, &*found.context_id), ("task-1", "ctx-1"));
    assert_eq!(found.artifacts, None);
}

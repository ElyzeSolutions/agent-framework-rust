//! Answers without a task.

use agent_framework_core::types::{AgentResponse, Content, JsonMap};
use serde_json::json;

use super::*;
use crate::fake_agent::{Act, assistant};
use crate::remote::metadata;

fn saying(change: impl FnOnce(&mut AgentResponse)) -> FakeAgent {
    let mut answer = AgentResponse::new(vec![assistant(vec![Content::text("Test response")])]);
    change(&mut answer);
    FakeAgent::new(Act::Say(Box::new(answer)))
}

async fn metadata_is(properties: serde_json::Value, is_streamed: bool) {
    let sent: JsonMap = serde_json::from_value(properties.clone()).unwrap();
    let is_empty = sent.is_empty();
    let agent = saying(|answer| answer.additional_properties = sent);
    let message = message_of(builder(&agent), hello(), is_streamed).await;
    let expected = if is_empty { None } else { metadata(properties) };
    assert_eq!(message.metadata, expected);
}

#[tokio::test]
async fn execute_async_when_response_has_additional_properties_returns_message_with_metadata_async()
{
    metadata_is(
        json!({"responseKey1": "responseValue1", "responseKey2": 123}),
        false,
    )
    .await;
}

#[tokio::test]
async fn execute_async_streaming_with_response_additional_properties_returns_message_with_metadata_async()
 {
    metadata_is(json!({"streamKey": "streamValue"}), true).await;
}

#[tokio::test]
async fn execute_async_when_response_has_empty_additional_properties_returns_message_with_null_metadata_async()
 {
    metadata_is(json!({}), false).await;
}

#[tokio::test]
async fn execute_async_streaming_with_null_additional_properties_returns_message_with_null_metadata_async()
 {
    metadata_is(json!({}), true).await;
}

async fn context_stays(is_streamed: bool) {
    let agent = FakeAgent::saying("Hi");
    let message = message_of(builder(&agent), hello_in("my-context-123"), is_streamed).await;
    assert_eq!(message.context_id.as_deref(), Some("my-context-123"));
    assert_eq!(message.task_id, None);
    assert_eq!(message.role, Role::Agent);
}

#[tokio::test]
async fn execute_async_when_message_has_context_id_uses_provided_context_id_async() {
    context_stays(false).await;
}

#[tokio::test]
async fn execute_async_streaming_uses_provided_context_id_async() {
    context_stays(true).await;
}

async fn context_is_new(is_streamed: bool) {
    let mut known = Vec::new();
    for context_id in [None, Some(String::new())] {
        let agent = FakeAgent::saying("Hi");
        let mut request = hello();
        request.message.context_id = context_id;
        let message = message_of(builder(&agent), request, is_streamed).await;
        known.push(message.context_id.unwrap());
    }
    assert!(known[0] != known[1] && known.iter().all(|id| !id.is_empty()));
}

#[tokio::test]
async fn execute_async_when_context_id_is_null_generates_context_id_async() {
    context_is_new(false).await;
}

#[tokio::test]
async fn execute_async_streaming_when_context_id_is_null_generates_context_id_async() {
    context_is_new(true).await;
}

async fn refuses(change: impl Fn(&mut Message), is_streamed: bool) {
    let agent = FakeAgent::saying("Hi");
    let server = server(builder(&agent), Answers::Messages);
    let mut request = hello();
    change(&mut request.message);
    let error = try_send(&server, request, is_streamed).await.unwrap_err();
    assert_eq!(error.code, error_code::UNSUPPORTED_OPERATION);
    assert_eq!(agent.requests().len(), 0);
}

fn refer(message: &mut Message) {
    message.reference_task_ids = Some(vec!["other-task-id".to_owned()]);
}

#[tokio::test]
async fn message_mode_with_task_operation_throws_unsupported_operation_async() {
    for is_streamed in [false, true] {
        let to_task = |message: &mut Message| message.task_id = Some("task-1".to_owned());
        refuses(to_task, is_streamed).await;
    }
    let agent = FakeAgent::saying("Hi");
    let server = server(builder(&agent), Answers::Messages);
    let request = serde_json::from_value(json!({"id": "task-1"})).unwrap();
    let error = server.cancel_task(&ServiceParams::new(), request).await;
    assert_eq!(error.unwrap_err().code, error_code::UNSUPPORTED_OPERATION);
}

#[tokio::test]
async fn execute_async_with_reference_task_ids_throws_not_supported_exception_async() {
    refuses(refer, false).await;
}

#[tokio::test]
async fn execute_async_streaming_with_reference_task_ids_throws_not_supported_exception_async() {
    refuses(refer, true).await;
}

#[tokio::test]
async fn execute_async_streaming_enqueues_single_aggregated_message_async() {
    let agent = FakeAgent::streaming(chunks());
    let message = message_of(builder(&agent), hello(), true).await;
    assert_eq!(message.parts, [Part::text("chunk 1chunk 2")]);
}

async fn stays_a_message(returns: bool) {
    let agent = FakeAgent::streaming(chunks());
    let message = message_of(builder(&agent), returning_immediately(returns), false).await;
    assert_eq!(message.parts, [Part::text("chunk 1chunk 2")]);
}

#[tokio::test]
async fn execute_async_when_return_message_mode_and_return_immediately_true_returns_message_async()
{
    stays_a_message(true).await;
}

#[tokio::test]
async fn execute_async_when_return_message_mode_and_return_immediately_false_returns_message_async()
{
    stays_a_message(false).await;
}

#[tokio::test]
async fn execute_async_streaming_response_id_is_used_as_message_id_async() {
    let agent = saying(|answer| answer.response_id = Some("resp-42".to_owned()));
    let message = message_of(builder(&agent), hello(), true).await;
    assert_eq!(message.message_id, "resp-42");
}

#[tokio::test]
async fn execute_async_streaming_when_response_id_is_null_generates_message_id_async() {
    let agent = saying(|answer| answer.response_id = Some(String::new()));
    let (one, other) = (
        message_of(builder(&agent), hello(), true).await.message_id,
        message_of(builder(&agent), hello(), true).await.message_id,
    );
    assert!(one != other && !one.is_empty());
}

/// A server that asks a function. It gives the texts of the messages that the function saw.
fn asking(
    agent: &FakeAgent,
    decision: Result<bool, A2AError>,
) -> (A2AServer, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let known = std::sync::Arc::clone(&seen);
    let answers = Answers::tasks_when(move |request| {
        let text = request.message.parts[0].as_text().unwrap().to_owned();
        known.lock().unwrap().push(text);
        let decision = decision.clone();
        async move { decision }
    });
    (server(builder(agent), answers), seen)
}

#[tokio::test]
async fn execute_async_dynamic_mode_with_false_callback_returns_message_async() {
    let (server, _) = asking(&FakeAgent::saying("Hi"), Ok(false));
    let items = try_send(&server, hello(), false).await.unwrap();
    assert_eq!(message(&items).parts, [Part::text("Hi")]);
}

#[tokio::test]
async fn execute_async_dynamic_mode_with_true_callback_returns_task_async() {
    let (server, _) = asking(&FakeAgent::saying("Hi"), Ok(true));
    let items = try_send(&server, hello(), false).await.unwrap();
    assert!(matches!(items[..], [StreamResponse::Task(_)]), "{items:?}");
}

#[tokio::test]
async fn execute_async_dynamic_mode_delegate_receives_request_context_async() {
    let (server, seen) = asking(&FakeAgent::saying("Hi"), Ok(false));
    try_send(&server, hello(), false).await.unwrap();
    assert_eq!(*seen.lock().unwrap(), ["Hello"]);
}

#[tokio::test]
async fn execute_async_dynamic_mode_when_callback_throws_propagates_exception_async() {
    let agent = FakeAgent::saying("Hi");
    let (server, _) = asking(&agent, Err(A2AError::invalid_params("Callback failed")));
    for is_streamed in [false, true] {
        let error = try_send(&server, hello(), is_streamed).await.unwrap_err();
        assert_eq!(error.message, "Callback failed");
    }
    assert_eq!(agent.requests().len(), 0);
}

#[tokio::test]
async fn execute_async_on_continuation_does_not_invoke_dynamic_mode_callback_async() {
    // The work of the task goes on somewhere else, so the task can get a message.
    let answer = with_token(AgentResponse::new(vec![assistant(vec![Content::text(
        "Working",
    )])]));
    let agent = FakeAgent::new(Act::Say(Box::new(answer)));
    let (server, seen) = asking(&agent, Ok(true));
    let items = try_send(&server, hello(), false).await.unwrap();
    let StreamResponse::Task(task) = &items[0] else {
        panic!("{items:?}");
    };
    let mut next = hello_in(&task.context_id);
    next.message.task_id = Some(task.id.clone());
    try_send(&server, next, false).await.unwrap();
    assert_eq!(agent.requests().len(), 2);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

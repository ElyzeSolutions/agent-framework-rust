//! What the agent knows of a request.

use agent_framework_a2a::A2ARequest;
use serde_json::Value;

use super::*;
use crate::remote::metadata;

/// What the agent sees of a request with these metadata and this configuration.
async fn seen(sent: Option<Value>, configuration: Option<Value>, is_streamed: bool) -> A2ARequest {
    let agent = FakeAgent::saying("Hi");
    let mut request = hello_in("ctx");
    request.metadata = sent.and_then(metadata);
    request.configuration = configuration.map(|json| serde_json::from_value(json).unwrap());
    let server = server(builder(&agent), Answers::Messages);
    try_send(&server, request, is_streamed).await.unwrap();
    let requests = agent.requests();
    // Another program cannot change how the agent runs.
    assert_eq!(requests[0].options.extra.len(), 0);
    requests[0].values.get::<A2ARequest>().unwrap().clone()
}

const CONFIGURATION: &str =
    r#"{"acceptedOutputModes": ["text/plain", "image/png"], "historyLength": 10}"#;

fn configuration() -> Value {
    serde_json::from_str(CONFIGURATION).unwrap()
}

async fn is_empty(is_streamed: bool) {
    let request = seen(None, None, is_streamed).await;
    assert_eq!(request.metadata.len(), 0);
    assert_eq!(request.configuration, None);
    assert_eq!(request.context_id, "ctx");
}

#[tokio::test]
async fn execute_async_when_metadata_is_null_passes_empty_options_to_run_streaming_async() {
    is_empty(false).await;
}

#[tokio::test]
async fn execute_async_streaming_with_null_metadata_passes_empty_options_async() {
    is_empty(true).await;
}

async fn has_metadata(is_streamed: bool) {
    let sent = json!({"key1": "value1", "key2": 42});
    let request = seen(Some(sent.clone()), None, is_streamed).await;
    assert_eq!(Value::Object(request.metadata), sent);
}

#[tokio::test]
async fn execute_async_when_metadata_is_non_empty_passes_options_with_additional_properties_to_run_async()
 {
    has_metadata(false).await;
}

#[tokio::test]
async fn execute_async_streaming_with_metadata_passes_options_with_additional_properties_async() {
    has_metadata(true).await;
}

async fn has_configuration(sent: Option<Value>, is_streamed: bool) {
    let request = seen(sent.clone(), Some(configuration()), is_streamed).await;
    let found = serde_json::to_value(request.configuration.unwrap()).unwrap();
    assert_eq!(found, configuration());
    assert_eq!(Value::Object(request.metadata), sent.unwrap_or(json!({})));
}

#[tokio::test]
async fn execute_async_when_configuration_is_provided_forwards_configuration_to_run_async() {
    has_configuration(None, false).await;
}

#[tokio::test]
async fn execute_async_streaming_with_configuration_passes_options_with_configuration_async() {
    has_configuration(None, true).await;
}

#[tokio::test]
async fn execute_async_when_configuration_and_metadata_are_provided_forwards_both_to_run_async() {
    has_configuration(Some(json!({"key1": "value1"})), false).await;
}

#[tokio::test]
async fn execute_async_when_configuration_requests_immediate_return_does_not_set_allow_background_responses_async()
 {
    // `seen` checks that the run has no option for the background.
    let request = seen(None, Some(json!({"returnImmediately": true})), false).await;
    assert_eq!(
        request.configuration.unwrap().return_immediately,
        Some(true)
    );
}

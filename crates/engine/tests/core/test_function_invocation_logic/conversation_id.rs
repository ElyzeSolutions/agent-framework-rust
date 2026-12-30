//! A service can keep the conversation. Its id goes from answer to request.

use agent_framework_core::types::{ChatResponse, Content};
use agent_framework_core::{ChatRequest, Session};
use agent_framework_testkit::{
    FakeClient, Play, answer, failing_tool, options, results, say, tool, update,
};
use serde_json::json;

use super::{call, empty_call, processed};

fn with_conversation(mut response: ChatResponse, id: &str) -> ChatResponse {
    response.conversation_id = Some(id.to_owned());
    response
}

fn conversation(request: &ChatRequest) -> Option<&str> {
    request.options.conversation_id.as_deref()
}

/// The one allowed error happens, and the run ends with an answer without tools.
async fn stop_after_error(is_streamed: bool) -> (FakeClient, ChatResponse) {
    let tool = failing_tool("error_function", "Function error");
    let first = answer(vec![empty_call("1", "error_function")]);
    let client = FakeClient::new([with_conversation(first, "resp_1")]);
    let session = Session::new();
    session.set_service_id(Some(json!("resp_seed")));
    let play = Play::new(&client, options(&[tool])).session(&session);
    let play = play.config(|config| config.limits.failed_batches = 1);
    let response = play.run(is_streamed).await.response().clone();
    (client, response)
}

#[tokio::test]
async fn test_function_invocation_stop_clears_conversation_id_non_stream() {
    let (client, response) = stop_after_error(false).await;
    assert_eq!(client.calls(), 2);
    assert_eq!(
        response.conversation_id, None,
        "it is the id of the last answer, and that has none"
    );
}

#[tokio::test]
async fn test_streaming_function_invocation_stop_clears_conversation_id() {
    let (client, response) = stop_after_error(true).await;
    assert_eq!(client.calls(), 2);
    assert_eq!(response.conversation_id, None);
}

#[tokio::test]
async fn test_conversation_id_handling() {
    let tool = tool("test_function", &["arg1"], processed);
    let client = FakeClient::new([
        with_conversation(
            answer(vec![call("1", "test_function", "value1")]),
            "conv_123",
        ),
        with_conversation(say("done"), "conv_123"),
    ]);
    let response = Play::new(&client, options(&[tool]))
        .whole()
        .await
        .unwrap()
        .response;
    assert_eq!(results(&response.messages), [("1", "Processed value1")]);
    assert_eq!(response.conversation_id.as_deref(), Some("conv_123"));
    // The service has the question and the call. It gets only the result.
    let sent = client.requests()[1].messages.clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(results(sent.visible()), [("1", "Processed value1")]);
}

#[tokio::test]
async fn test_conversation_id_updated_in_options_between_tool_iterations() {
    for is_streamed in [false, true] {
        let tool = tool("test_func", &["arg1"], processed);
        let mut first = update(vec![call("call_1", "test_func", "v1")]);
        first.conversation_id = Some("conv_after_first_call".to_owned());
        let client = if is_streamed {
            let last = update(vec![Content::text("streaming done")]);
            FakeClient::new([vec![first], vec![last]])
        } else {
            let first = answer(vec![call("call_1", "test_func", "v1")]);
            let last = with_conversation(say("done"), "conv_after_second_call");
            FakeClient::new([with_conversation(first, "conv_after_first_call"), last])
        };
        let mut options = options(&[tool]);
        options.conversation_id = Some("conv_initial".to_owned());
        let played = Play::new(&client, options).run(is_streamed).await;
        assert!(played.end.is_ok());
        let requests = client.requests();
        let ids: Vec<_> = requests.iter().map(conversation).collect();
        assert_eq!(ids, [Some("conv_initial"), Some("conv_after_first_call")]);
    }
}

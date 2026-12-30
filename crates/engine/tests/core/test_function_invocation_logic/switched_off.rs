//! Without the loop, a run is one model call.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::Content;
use agent_framework_core::{ChatContext, MiddlewareSet, Values, from_fn};
use agent_framework_testkit::{FakeClient, Play, options, say, tool, update};
use serde_json::json;

use super::processed;

const ANSWER: &str = "response without function calling";

#[tokio::test]
async fn test_function_invocation_config_enabled_false() {
    let tool = tool("test_function", &["arg1"], processed);
    let client = FakeClient::new([say(ANSWER)]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let response = play
        .config(|config| config.is_enabled = false)
        .whole()
        .await
        .unwrap()
        .response;
    assert_eq!((tool.call_count(), client.calls()), (0, 1));
    assert_eq!(response.messages.len(), 1);
    assert_eq!(response.text(), ANSWER);
}

#[tokio::test]
async fn test_function_invocation_config_enabled_false_preserves_invocation_kwargs() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let middleware =
        MiddlewareSet::new().with_chat(from_fn(move |context: &mut ChatContext, next| {
            let values = context.request.call.values.all_json().clone();
            log.lock().unwrap().push(values);
            Box::pin(async move { next.run(context).await })
        }));
    let client = FakeClient::new([say(ANSWER)]);
    let play = Play::new(
        &client,
        options(&[tool("test_function", &["arg1"], processed)]),
    );
    let play = play
        .middleware(middleware)
        .config(|config| config.is_enabled = false);
    let values = Values::new().with_json("tool_request_id", "tool-123");
    play.request(|request| request.values = values)
        .whole()
        .await
        .unwrap();
    let expected = json!([{"tool_request_id": "tool-123"}]);
    assert_eq!(json!(*seen.lock().unwrap()), expected);
}

#[tokio::test]
async fn test_streaming_function_invocation_config_enabled_false() {
    let tool = tool("test_function", &["arg1"], processed);
    let client = FakeClient::new([vec![update(vec![Content::text(ANSWER)])]]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let played = play
        .config(|config| config.is_enabled = false)
        .stream()
        .await;
    assert_eq!((tool.call_count(), client.calls()), (0, 1));
    assert_eq!(played.updates.len(), 1);
    assert_eq!(played.response().text(), ANSWER);
}

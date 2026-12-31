//! The history of an agent after a run.

use agent_framework_core::Session;
use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, TestAgent, answer, describe, saved_history, say, tool};
use serde_json::json;

#[tokio::test]
async fn run_async_per_service_call_persistence_simple_response_persists_correct_history_async() {
    let client = FakeClient::new([say("Hi there")]);
    let agent = TestAgent::with_history(&client, &[]).each_call();
    let session = Session::new();
    agent.run(&session, ["Hello"], false).await.end.unwrap();
    assert_eq!(client.calls(), 1);
    let expected = ["user:text:Hello", "assistant:text:Hi there"];
    assert_eq!(describe(&saved_history(&session)), expected);
}

#[tokio::test]
async fn run_async_per_service_call_persistence_function_calling_loop_persists_correct_history_async()
 {
    let arguments = json!({"city": "Amsterdam"}).to_string();
    let weather = Content::function_call("call1", "GetWeather", arguments);
    let client = FakeClient::new([answer(vec![weather]), say("It is sunny and 22°C.")]);
    let tool = tool("GetWeather", &["city"], |_| "Sunny, 22°C".to_owned());
    let agent = TestAgent::with_history(&client, &[tool]).each_call();
    let session = Session::new();
    let input = ["What's the weather?"];
    agent.run(&session, input, false).await.end.unwrap();
    assert_eq!(client.calls(), 2);
    let expected = [
        "user:text:What's the weather?",
        "assistant:function_call:call1",
        "tool:function_result:call1",
        "assistant:text:It is sunny and 22°C.",
    ];
    assert_eq!(describe(&saved_history(&session)), expected);
}

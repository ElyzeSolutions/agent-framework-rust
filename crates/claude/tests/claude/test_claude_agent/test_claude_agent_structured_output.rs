use agent_framework_claude::structured_output;
use agent_framework_core::AgentExt;
use agent_framework_testkit::in_time;
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::fake::{FakeClaude, assistant, result, text_delta, turn};

fn structured(value: &Value) -> FakeClaude {
    let text = value.to_string();
    let end = result("session-123", &json!({ "structured_output": value }));
    FakeClaude::saying([text_delta(&text), assistant(&text), end])
}

#[tokio::test]
async fn test_structured_output_propagated_to_response() {
    let data = json!({ "name": "Alice", "age": 30 });
    let fake = structured(&data);
    let answer = in_time(fake.agent().run("Return structured data"))
        .await
        .unwrap();
    assert_eq!(structured_output(&answer), Some(&data));
}

#[tokio::test]
async fn test_structured_output_none_when_not_present() {
    let fake = FakeClaude::saying(turn("Hello!", "session-123"));
    let answer = in_time(fake.agent().run("Hello")).await.unwrap();
    assert_eq!(structured_output(&answer), None);
}

#[tokio::test]
async fn test_structured_output_with_streaming() {
    let data = json!({ "key": "value" });
    let fake = structured(&data);
    let mut stream = fake.agent().run("Return structured data").stream();
    while let Some(update) = in_time(stream.next()).await {
        update.unwrap();
    }
    let answer = in_time(stream.finish()).await.unwrap();
    assert_eq!(structured_output(&answer), Some(&data));
}

#[tokio::test]
async fn test_structured_output_with_error_does_not_propagate() {
    let end = json!({
        "subtype": "error",
        "is_error": true,
        "result": "Something went wrong",
        "structured_output": { "some": "data" },
    });
    let fake = FakeClaude::saying([result("error-session", &end)]);
    let error = in_time(fake.agent().run("Hello")).await.unwrap_err();
    assert!(error.to_string().contains("Something went wrong"));
}

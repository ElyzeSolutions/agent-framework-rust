use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{
    ChatResponseUpdate, ContentKind, FinishReason, MergeMode, Role, UsageDetails,
};
use agent_framework_core::{ChatOptions, ChatRequest};
use serde_json::{Value, json};

use crate::service::{Service, body_of, client_of, hello, ok, says_hi, streamed, whole, with};

const SOL: &str = "us.openai.gpt-6-sol";

/// The real answer does not have the model.
fn without_model() -> Value {
    json!({
        "output": {"message": {"role": "assistant", "content": [{"text": "hi"}]}},
        "stopReason": "end_turn",
        "usage": {"inputTokens": 3, "outputTokens": 1, "totalTokens": 4},
    })
}

fn for_sol() -> ChatRequest {
    with(ChatOptions {
        model: Some(SOL.into()),
        ..ChatOptions::default()
    })
}

#[tokio::test]
async fn test_get_response_invokes_bedrock_runtime() {
    use agent_framework_core::types::Message;

    let service = Service::json(says_hi());
    let client = client_of(&service, "amazon.titan-text");
    let messages = vec![Message::system("You are concise."), Message::user("hello")];
    let options = ChatOptions {
        max_tokens: Some(32),
        ..ChatOptions::default()
    };
    let process = FreshProcess::start();
    let response = whole(&client, ChatRequest::new(messages, options))
        .await
        .unwrap();
    assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 58)));

    let calls = service.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["modelId"], "amazon.titan-text");
    assert_eq!(calls[0]["messages"][0]["content"][0]["text"], "hello");
    let contents = &response.messages[0].contents;
    assert_eq!(contents[0].as_text(), Some("Bedrock says hi"));
    let usage = response.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(10));
}

#[tokio::test]
async fn test_get_response_reports_the_requested_model() {
    use agent_framework_bedrock::BedrockChatClient;
    use agent_framework_core::Environment;

    for model in ["amazon.titan-text", ""] {
        let service = Service::json(without_model());
        let builder = BedrockChatClient::builder().environment(Environment::empty());
        let builder = builder.model(model).transport(service.clone());
        let response = whole(&builder.build().unwrap(), for_sol()).await.unwrap();
        assert_eq!(service.calls()[0]["modelId"], SOL);
        assert_eq!(response.model.as_deref(), Some(SOL));
    }
}

#[tokio::test]
async fn test_streaming_and_non_streaming_report_the_same_model() {
    let service = Service::new(|request| {
        if request.path.ends_with("/converse-stream") {
            assert!(request.call.streamed);
            ok(body_of(&[
                json!({"messageStart": {"role": "assistant"}}),
                json!({"contentBlockDelta": {"delta": {"text": "hi"}, "contentBlockIndex": 0}}),
                json!({"contentBlockStop": {"contentBlockIndex": 0}}),
                json!({"messageStop": {"stopReason": "end_turn"}}),
            ]))
        } else {
            assert!(request.path.ends_with("/converse"));
            ok(without_model().to_string())
        }
    });
    let client = client_of(&service, "amazon.titan-text");
    let (_, one) = streamed(&client, for_sol()).await.unwrap();
    let two = whole(&client, for_sol()).await.unwrap();
    for response in [one, two] {
        assert_eq!(response.text(), "hi");
        assert_eq!(response.model.as_deref(), Some(SOL));
    }
    assert!(service.calls().iter().all(|call| call["modelId"] == SOL));
}

#[tokio::test]
async fn test_stream_yields_updates_as_converse_stream_events_arrive() {
    let service = Service::events(vec![
        json!({"messageStart": {"role": "assistant"}}),
        json!({"contentBlockDelta": {"delta": {"text": "Checking"}, "contentBlockIndex": 0}}),
        json!({"contentBlockDelta": {"delta": {"text": " the weather."}, "contentBlockIndex": 0}}),
        json!({"contentBlockStop": {"contentBlockIndex": 0}}),
        json!({"contentBlockStart": {
            "start": {"toolUse": {"toolUseId": "call-1", "name": "get_weather"}},
            "contentBlockIndex": 1,
        }}),
        json!({"contentBlockDelta": {"delta": {"toolUse": {"input": "{\"city\":"}}, "contentBlockIndex": 1}}),
        json!({"contentBlockDelta": {"delta": {"toolUse": {"input": " \"Rome\"}"}}, "contentBlockIndex": 1}}),
        json!({"contentBlockStop": {"contentBlockIndex": 1}}),
        json!({"messageStop": {"stopReason": "tool_use"}}),
        json!({"metadata": {
            "usage": {"inputTokens": 47, "outputTokens": 18, "totalTokens": 65},
            "metrics": {"latencyMs": 9},
        }}),
    ]);
    let (updates, response) = streamed(&client_of(&service, SOL), hello()).await.unwrap();

    let texts: Vec<_> = updates.iter().map(ChatResponseUpdate::text).collect();
    let texts: Vec<_> = texts.iter().filter(|text| !text.is_empty()).collect();
    assert_eq!(texts, ["Checking", " the weather."]);
    assert!(
        updates
            .iter()
            .all(|update| update.role == Some(Role::ASSISTANT))
    );
    for content in updates.iter().flat_map(|update| &update.contents) {
        let mode = match &content.kind {
            ContentKind::Text(_) | ContentKind::FunctionCall(_) => MergeMode::Append,
            ContentKind::Usage(_) => MergeMode::Replace,
            other => panic!("{other:?}"),
        };
        assert_eq!(content.merge_mode, Some(mode));
    }
    assert_eq!(response.text(), "Checking the weather.");
    let mut contents = response.messages[0].contents.iter();
    let call = contents
        .find_map(|content| content.as_function_call())
        .unwrap();
    assert_eq!(call.call_id, "call-1");
    assert_eq!(call.name, "get_weather");
    assert_eq!(Value::from(call.arguments_map()), json!({"city": "Rome"}));
    assert_eq!(response.finish_reason, Some(FinishReason::TOOL_CALLS));
    let usage = response.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::OUTPUT), Some(18));
    assert_eq!(response.model.as_deref(), Some(SOL));
}

use agent_framework_core::types::{ErrorKind, FunctionResult, UsageDetails};
use agent_framework_core::{ChatOptions, Tool};
use serde_json::{Value, json};

use crate::service::{fields, map, read, read_blocks, with};

async fn usage(usage: Value) -> Option<UsageDetails> {
    let answer = json!({"output": {}, "usage": usage});
    read(answer).await.unwrap().usage_details
}

#[tokio::test]
async fn test_process_converse_response_preserves_non_ascii_in_json_block() {
    let payload = json!({"greeting": "你好世界", "emoji": "🎉"});
    let response = read(json!({
        "modelId": "amazon.titan-text",
        "output": {
            "completionReason": "end_turn",
            "message": {"role": "assistant", "content": [{"json": payload}]},
        },
    }));
    let text = response.await.unwrap().messages[0].text();
    assert!(text.contains("你好世界") && text.contains("🎉"));
    assert!(!text.contains("\\u"));
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), payload);
}

#[tokio::test]
async fn test_parse_usage_surfaces_cache_tokens() {
    let details = usage(json!({
        "inputTokens": 10,
        "outputTokens": 5,
        "totalTokens": 15,
        "cacheReadInputTokens": 8,
        "cacheWriteInputTokens": 3,
    }));
    let details = details.await.unwrap();
    assert_eq!(details.get(UsageDetails::INPUT), Some(21));
    assert_eq!(details.get(UsageDetails::CACHE_READ), Some(8));
    assert_eq!(details.get(UsageDetails::CACHE_CREATION), Some(3));
}

#[tokio::test]
async fn test_parse_usage_returns_none_when_no_recognized_keys() {
    assert_eq!(usage(json!({"unexpected": 1})).await, None);
    assert_eq!(usage(json!({})).await, None);
    assert_eq!(usage(Value::Null).await, None);
}

#[tokio::test]
async fn test_invoke_converse_requires_mapping_response() {
    let error = read(json!(["not", "a", "mapping"])).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    assert!(error.message().contains("must be a mapping"));
}

#[tokio::test]
async fn test_prepare_tools_parse_message_contents_and_finish_reason_helpers() {
    // A tool of the service goes out as it is.
    let tool =
        json!({"toolSpec": {"name": "keep", "description": "desc", "inputSchema": {"json": {}}}});
    let options = ChatOptions {
        tools: vec![Tool::service(map(tool.clone()))],
        ..ChatOptions::default()
    };
    assert_eq!(
        fields(&with(options))["toolConfig"],
        json!({"tools": [tool]})
    );

    let results = async |content: Value| -> FunctionResult {
        let block = json!([{"toolResult": {"status": "failure", "content": content}}]);
        let contents = read_blocks(block).await.unwrap();
        contents[0].as_function_result().unwrap().clone()
    };
    let bad = results(json!([{"text": "bad"}])).await;
    let exception = bad.exception.as_deref();
    assert_eq!(exception, Some("Bedrock tool result status: failure"));
    assert_eq!(bad.result, Some("bad".into()));
    assert!(bad.call_id.starts_with("tool-call-"));

    let value = async |content: Value| -> Value {
        let text = results(content).await.text().to_owned();
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    assert_eq!(value(Value::Null).await, "");
    assert_eq!(value(json!([{"text": "ok"}])).await, "ok");
    let mixed = value(json!([{"json": {"x": 1}}, 7])).await;
    assert_eq!(mixed, json!([{"x": 1}, 7]));
    assert_eq!(value(json!({"json": {"x": 1}})).await, json!({"x": 1}));
    assert_eq!(value(json!({"text": "ok"})).await, "ok");

    let ignored = read_blocks(json!([{"image": "ignored"}])).await;
    assert_eq!(ignored.unwrap().len(), 0);
    let nameless = json!([{"toolUse": {"name": "x"}}]);
    let call = read_blocks(nameless).await.unwrap().remove(0);
    let id = &call.as_function_call().unwrap().call_id;
    assert!(id.starts_with("tool-call-"));
    assert_eq!(
        read(json!({"output": {}})).await.unwrap().finish_reason,
        None
    );
}

#[tokio::test]
async fn test_parse_message_contents_requires_tool_use_name() {
    let error = read_blocks(json!([{"toolUse": {"toolUseId": "call-1"}}])).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    assert!(error.message().contains("missing required tool name"));
}

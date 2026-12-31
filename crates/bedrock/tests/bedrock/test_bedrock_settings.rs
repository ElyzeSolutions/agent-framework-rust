use agent_framework_bedrock::BedrockChatClient;
use agent_framework_core::types::{Content, FinishReason, Message};
use agent_framework_core::{ChatOptions, Environment, Tool, ToolChoice};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::service::{assistant, conversation, fields, read, tool_result, with};

#[derive(Deserialize, JsonSchema)]
struct WeatherArgs {
    location: String,
}

#[test]
fn test_settings_load_from_environment() {
    let environment = Environment::empty()
        .with("BEDROCK_REGION", "us-west-2")
        .with("BEDROCK_CHAT_MODEL", "anthropic.claude-v2");
    let builder = BedrockChatClient::builder().environment(environment);
    let client = builder.build().unwrap();
    assert_eq!(client.region(), "us-west-2");
    assert_eq!(client.model(), Some("anthropic.claude-v2"));
}

#[test]
fn test_build_request_includes_tool_config() {
    let tool = Tool::new("get_weather", "desc", async |args: WeatherArgs| {
        format!("Weather in {}", args.location)
    });
    let options = ChatOptions {
        tools: vec![tool],
        tool_choice: Some(ToolChoice::function("get_weather")),
        ..ChatOptions::default()
    };
    let config = fields(&with(options))["toolConfig"].clone();
    assert_eq!(config["tools"][0]["toolSpec"]["name"], "get_weather");
    assert_eq!(
        config["toolChoice"],
        json!({"tool": {"name": "get_weather"}})
    );
}

#[test]
fn test_build_request_serializes_tool_history() {
    let call = Content::function_call("call-1", "get_weather", r#"{"location": "SEA"}"#);
    let messages = conversation(vec![
        Message::user("how's weather?"),
        assistant(vec![call]),
        tool_result("call-1", r#"{"answer": "72F"}"#),
    ]);
    let call = &messages[1]["content"][0]["toolUse"];
    assert_eq!(call["name"], "get_weather");
    assert_eq!(call["input"], json!({"location": "SEA"}));
    let result = &messages[2]["content"][0]["toolResult"];
    assert_eq!(result["toolUseId"], "call-1");
    assert_eq!(result["content"][0]["json"], json!({"answer": "72F"}));
}

#[tokio::test]
async fn test_process_response_parses_tool_use_and_result() {
    let response = read(json!({
        "modelId": "model",
        "output": {
            "message": {"id": "msg-1", "content": [
                {"toolUse": {"toolUseId": "call-1", "name": "get_weather", "input": {"location": "NYC"}}},
                {"text": "Calling tool"},
            ]},
            "completionReason": "tool_use",
        },
    }));
    let response = response.await.unwrap();
    let contents = &response.messages[0].contents;
    assert_eq!(contents[0].as_function_call().unwrap().name, "get_weather");
    assert_eq!(contents[1].as_text(), Some("Calling tool"));
    assert_eq!(response.finish_reason, Some(FinishReason::TOOL_CALLS));
}

#[tokio::test]
async fn test_map_finish_reason_maps_guardrail_intervention() {
    let answer = json!({"output": {}, "stopReason": "guardrail_intervened"});
    let response = read(answer).await.unwrap();
    assert_eq!(response.finish_reason, Some(FinishReason::CONTENT_FILTER));
}

#[tokio::test]
async fn test_process_response_parses_tool_result() {
    let result =
        json!({"toolUseId": "call-1", "status": "success", "content": [{"json": {"answer": 42}}]});
    let response = read(json!({
        "modelId": "model",
        "output": {
            "message": {"id": "msg-2", "content": [{"toolResult": result}]},
            "completionReason": "end_turn",
        },
    }));
    let response = response.await.unwrap();
    let result = response.messages[0].contents[0].as_function_result();
    let result = result.unwrap();
    assert!(
        result
            .result
            .as_ref()
            .map(Value::to_string)
            .unwrap()
            .contains("answer")
    );
    assert!(result.items.is_some());
}

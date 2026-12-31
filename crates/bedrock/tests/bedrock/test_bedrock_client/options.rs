use agent_framework_bedrock::BedrockChatClient;
use agent_framework_core::types::{ErrorKind, JsonMap, Message};
use agent_framework_core::{ChatOptions, ChatRequest, Environment, Tool, ToolChoice};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::service::{
    Service, client, client_of, fields, hello, map, of, says_hi, streamed, whole, with,
};

const PROMPT: &str = "arn:aws:bedrock:us-east-1:123456789012:prompt/PROMPT1234:1";

fn weather() -> Tool {
    let spec =
        json!({"name": "get_weather", "description": "Get weather", "inputSchema": {"json": {}}});
    Tool::service(map(json!({"toolSpec": spec})))
}

fn choice(choice: ToolChoice, tools: Vec<Tool>) -> ChatRequest {
    with(ChatOptions {
        tools,
        tool_choice: Some(choice),
        ..ChatOptions::default()
    })
}

fn extra(extra: Value) -> ChatRequest {
    with(ChatOptions {
        extra: map(extra),
        ..ChatOptions::default()
    })
}

fn keys(fields: &JsonMap) -> Vec<&str> {
    let mut keys: Vec<_> = fields.keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

#[test]
fn test_build_request_requires_non_system_messages() {
    let request = of(vec![Message::system("Only system text")]);
    let error = client().prepare(&request).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[test]
fn test_prepare_options_tool_choice_none_omits_tool_config() {
    let fields = fields(&choice(ToolChoice::NONE, vec![weather()]));
    assert!(!fields.contains_key("toolConfig"));
}

#[test]
fn test_prepare_options_tool_choice_auto_includes_tool_config() {
    let fields = fields(&choice(ToolChoice::AUTO, vec![weather()]));
    assert_eq!(fields["toolConfig"]["toolChoice"], json!({"auto": {}}));
}

#[test]
fn test_prepare_options_tool_choice_required_includes_any() {
    let fields = fields(&choice(ToolChoice::REQUIRED, vec![weather()]));
    assert_eq!(fields["toolConfig"]["toolChoice"], json!({"any": {}}));
}

#[test]
fn test_prepare_options_tool_choice_auto_without_tools_omits_tool_config() {
    let fields = fields(&choice(ToolChoice::AUTO, Vec::new()));
    assert!(!fields.contains_key("toolConfig"));
}

#[test]
fn test_prepare_options_tool_choice_required_without_tools_raises() {
    let error = client().prepare(&choice(ToolChoice::REQUIRED, Vec::new()));
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = "tool_choice='required' requires at least one tool";
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_prepare_options_requires_model_when_unset() {
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let client = builder.transport(Service::json(says_hi())).build().unwrap();
    let error = client.prepare(&hello()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("Bedrock model is required"));
}

#[test]
fn test_prepare_options_adds_instructions_and_sampling_settings() {
    let messages = vec![
        Message::system("Original system prompt"),
        Message::user("hello"),
    ];
    let options = ChatOptions {
        instructions: Some("Runtime instructions".into()),
        temperature: Some(0.2),
        top_p: Some(0.9),
        stop: Some(vec!["DONE".into()]),
        max_tokens: Some(5),
        ..ChatOptions::default()
    };
    let fields = fields(&ChatRequest::new(messages, options));
    let system = json!([{"text": "Runtime instructions"}, {"text": "Original system prompt"}]);
    assert_eq!(fields["system"], system);
    let inference =
        json!({"maxTokens": 5, "temperature": 0.2, "topP": 0.9, "stopSequences": ["DONE"]});
    assert_eq!(fields["inferenceConfig"], inference);
}

#[tokio::test]
async fn test_get_response_forwards_bedrock_specific_options() {
    let service = Service::json(says_hi());
    let options = json!({
        "additionalModelRequestFields": {"reasoning": {"effort": "low"}},
        "guardrailConfig": {"guardrailIdentifier": "gr-123", "guardrailVersion": "1"},
        "performanceConfig": {"latency": "optimized"},
        "requestMetadata": {"tenant": "contoso"},
        "promptVariables": {"topic": {"text": "hash maps"}},
    });
    let client = client_of(&service, "us.openai.gpt-6-sol");
    whole(&client, extra(options.clone())).await.unwrap();
    let sent = &service.calls()[0];
    for (key, value) in map(options) {
        assert_eq!(sent[&key], value, "{key}");
    }
}

#[tokio::test]
async fn test_guardrail_stream_processing_mode_is_sent_only_to_converse_stream() {
    let stop = json!({"messageStop": {"stopReason": "end_turn"}});
    let service = Service::new(move |request| {
        let events = crate::service::body_of(std::slice::from_ref(&stop));
        if request.call.streamed {
            crate::service::ok(events)
        } else {
            crate::service::ok(says_hi().to_string())
        }
    });
    let client = client_of(&service, "us.openai.gpt-6-sol");
    let guardrail = json!({"guardrailIdentifier": "gr-123", "guardrailVersion": "1", "streamProcessingMode": "async"});
    let request = extra(json!({"guardrailConfig": guardrail}));
    whole(&client, request.clone()).await.unwrap();
    streamed(&client, request.clone()).await.unwrap();

    let calls = service.calls();
    let without = json!({"guardrailIdentifier": "gr-123", "guardrailVersion": "1"});
    assert_eq!(calls[0]["guardrailConfig"], without);
    assert_eq!(calls[1]["guardrailConfig"], guardrail);
    assert_eq!(request.options.extra["guardrailConfig"], guardrail);
}

#[test]
fn test_prepare_options_prompt_management_arn_omits_fields_converse_rejects() {
    let client = client_of(&Service::json(says_hi()), PROMPT);
    let logs = Logs::start();
    let mut request = extra(json!({"promptVariables": {"topic": {"text": "hash maps"}}}));
    let body = client.prepare(&request).unwrap();
    assert_eq!(body.model, PROMPT);
    assert_eq!(keys(&body.fields), ["messages", "promptVariables"]);
    assert!(logs.warnings().is_empty(), "nobody asked for a limit");

    let options = &mut request.options;
    options.instructions = Some("Be brief.".into());
    options.temperature = Some(0.2);
    options.tools = vec![weather()];
    let reasoning = json!({"reasoning": {"effort": "low"}});
    let key = "additionalModelRequestFields".to_owned();
    options.extra.insert(key, reasoning);
    let body = client.prepare(&request).unwrap();
    assert_eq!(keys(&body.fields), ["messages", "promptVariables"]);
    let warnings = logs.warnings().join("\n");
    let names = "inferenceConfig, system, toolConfig, additionalModelRequestFields";
    assert!(warnings.contains(names), "{warnings}");
}

#[test]
fn test_prepare_options_keeps_per_call_client_kwargs() {
    let guardrail = json!({"guardrailIdentifier": "gr-1", "guardrailVersion": "DRAFT"});
    let more = json!({"guardrailConfig": guardrail, "requestMetadata": {"channel": "test"}});
    let fields = fields(&extra(more));
    assert_eq!(fields["guardrailConfig"], guardrail);
    assert_eq!(fields["requestMetadata"], json!({"channel": "test"}));
}

#[test]
fn test_prepare_options_prompt_cleanup_uses_overridden_model_id() {
    let body = client()
        .prepare(&extra(json!({"modelId": PROMPT})))
        .unwrap();
    assert!(body.model.contains(":prompt/"));
    assert_eq!(keys(&body.fields), ["messages"]);
}

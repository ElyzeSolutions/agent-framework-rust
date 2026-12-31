//! Options of a request.

use std::time::Duration;

use agent_framework_core::types::{Content, ErrorKind, Message};
use agent_framework_core::{ChatOptions, ChatRequest, ResponseFormat, Tool, ToolChoice};
use http::StatusCode;
use serde_json::json;

use crate::requests::{
    Service, body, body_of, client_of, continued, hello, map, open, send, stateless, types, whole,
    write,
};

fn weather() -> Tool {
    let schema = json!({"type": "object", "properties": {"location": {"type": "string"}}});
    Tool::declaration("get_weather", "The weather.", schema)
}

/// A question, a call after some reasoning, and the result of the call.
fn hotels(reasoning: &str, call: &str, item: &str) -> Vec<Message> {
    let mut thought = Content::reasoning("I need to search for hotels");
    thought.as_reasoning_mut().unwrap().id = Some(reasoning.into());
    let thought = thought.with_property("status", "completed");
    let search = Content::function_call(call, "search_hotels", r#"{"city": "Paris"}"#);
    vec![
        crate::requests::assistant(vec![thought, search.with_property("fc_id", item)]),
        Message::tool(vec![Content::function_result(
            call,
            "Found 3 hotels in Paris",
        )]),
    ]
}

#[test]
fn test_get_response_with_invalid_input() {
    let service = Service::new();
    let request = ChatRequest::new(Vec::<Message>::new(), ChatOptions::default());
    let error = send(&client_of(&service), request).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("Messages are required"));
    assert!(service.requests().is_empty());
}

#[test]
fn test_get_response_with_all_parameters() {
    let schema = json!({"type": "object", "properties": {"location": {"type": "string"}}});
    let options = ChatOptions {
        instructions: Some("You are a helpful assistant".into()),
        max_tokens: Some(100),
        allow_multiple_tool_calls: Some(true),
        model: Some("gpt-4".into()),
        response_format: Some(ResponseFormat::schema("OutputStruct", schema)),
        seed: Some(42),
        store: Some(true),
        temperature: Some(0.7),
        tool_choice: Some(ToolChoice::AUTO),
        tools: vec![weather()],
        top_p: Some(0.9),
        user: Some("test-user".into()),
        extra: map(json!({
            "include": ["message.output_text.logprobs"],
            "previous_response_id": "prev-123",
            "reasoning": {"chain_of_thought": "enabled"},
            "service_tier": "auto",
            "truncation": "auto",
            "timeout": 30.0,
            "additional_properties": {"custom": "value"},
        })),
        ..ChatOptions::default()
    };
    let service = Service::new();
    let _ = send(&client_of(&service), hello(options));
    assert_eq!(
        service.request().call.idle_timeout,
        Some(Duration::from_secs(30))
    );
    let mut sent = service.body();
    let fields = sent.as_object_mut().unwrap();
    let (tools, text) = (
        fields.remove("tools").unwrap(),
        fields.remove("text").unwrap(),
    );
    assert_eq!(tools.as_array().unwrap().len(), 1);
    assert_eq!(tools[0]["type"], "function");
    assert_eq!(tools[0]["name"], "get_weather");
    assert_eq!(text["format"]["type"], "json_schema");
    assert_eq!(text["format"]["name"], "OutputStruct");
    // The API has no field for `seed`, and `timeout` is about the connection.
    assert_eq!(
        sent,
        json!({
            "include": ["message.output_text.logprobs"],
            "instructions": "You are a helpful assistant",
            "max_output_tokens": 100,
            "parallel_tool_calls": true,
            "model": "gpt-4",
            "previous_response_id": "prev-123",
            "reasoning": {"chain_of_thought": "enabled"},
            "service_tier": "auto",
            "store": true,
            "stream": true,
            "temperature": 0.7,
            "tool_choice": "auto",
            "top_p": 0.9,
            "user": "test-user",
            "truncation": "auto",
            "additional_properties": {"custom": "value"},
            "input": [{
                "type": "message",
                "role": "user",
                "content": [{"type": "input_text", "text": "Hello"}],
            }],
        })
    );
}

#[test]
fn test_prepare_request_does_not_duplicate_encrypted_reasoning_include() {
    let include = json!([
        "reasoning.encrypted_content",
        "message.output_text.logprobs"
    ]);
    let sent = body_of(open(json!({"include": include})));
    assert_eq!(sent["include"], include);
}

#[test]
fn test_prepare_options_store_parameter_handling() {
    let with = |store, conversation: Option<&str>| {
        body_of(ChatOptions {
            store,
            conversation_id: conversation.map(str::to_owned),
            ..ChatOptions::default()
        })
    };
    let sent = with(Some(true), Some("test-conversation-123"));
    assert_eq!(sent["store"], true);
    assert_eq!(sent["previous_response_id"], "test-conversation-123");
    let sent = with(Some(false), Some(""));
    assert_eq!(sent["store"], false);
    let open = body_of(open(json!({"store": null, "conversation_id": null})));
    for sent in [open, with(None, None)] {
        assert!(sent.get("store").is_none());
        assert!(sent.get("previous_response_id").is_none());
    }
}

#[test]
fn test_prepare_options_store_false_rejects_non_replayable_reasoning_items() {
    let options = ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    };
    let mut messages = vec![Message::user("search for hotels")];
    messages.extend(hotels("rs_test123", "call_1", "fc_test456"));
    let error = write(&messages, options).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    let (_, rest) = error.message().split_once("rs_test123").unwrap();
    assert!(rest.contains("call_1"));
}

#[test]
fn test_prepare_options_with_conversation_id_strips_server_issued_items() {
    let mut messages = vec![Message::user("search for hotels")];
    messages.extend(hotels("rs_test123", "call_1", "fc_test456"));
    let options = ChatOptions {
        store: Some(false),
        conversation_id: Some("resp_prev123".into()),
        ..ChatOptions::default()
    };
    let sent = body(&ChatRequest::new(messages, options));
    let input = sent["input"].as_array().unwrap();
    assert_eq!(types(input), ["message", "function_call_output"]);
    assert_eq!(input[1]["call_id"], "call_1");
    assert_eq!(sent["previous_response_id"], "resp_prev123");
}

#[test]
fn test_prepare_options_with_conversation_id_strips_server_items_for_mixed_history_and_live() {
    let mut history = hotels("rs_history123", "call_history", "fc_history456");
    let source = json!({"source_id": "history", "source_type": "InMemoryHistoryProvider"});
    history[0] = history[0].clone().with_property("_attribution", source);
    let live = hotels("rs_live123", "call_live", "fc_live456");
    let input = continued(&[history, live].concat());
    assert_eq!(types(&input), ["function_call_output"; 2]);
    assert_eq!(input[0]["call_id"], "call_history");
    assert_eq!(input[1]["call_id"], "call_live");
}

#[test]
fn test_instructions_passed_natively_not_as_system_message() {
    for conversation in [None, Some("resp_456"), Some("conv_abc123")] {
        let service = Service::new();
        let options = ChatOptions {
            instructions: Some("Reply in uppercase.".into()),
            conversation_id: conversation.map(str::to_owned),
            ..ChatOptions::default()
        };
        let _ = send(&client_of(&service), whole(hello(options)));
        let sent = service.body();
        assert_eq!(sent["instructions"], "Reply in uppercase.");
        assert_eq!(sent["input"].as_array().unwrap().len(), 1);
        assert_eq!(sent["input"][0]["role"], "user");
    }
}

/// A token in the typed options makes another request, see `own`. In the open options it says nothing to the service.
#[test]
fn test_prepare_options_excludes_continuation_token() {
    let sent = body_of(open(json!({
        "model": "test-model",
        "continuation_token": {"response_id": "resp_123"},
        "background": true,
    })));
    assert!(sent.get("continuation_token").is_none());
    assert_eq!(sent["background"], true);
}

#[test]
fn test_prepare_options_prompt_cache_options_passthrough() {
    let cache = json!({"mode": "explicit", "ttl": "30m"});
    let sent = body_of(open(json!({"prompt_cache_options": cache})));
    assert_eq!(sent["prompt_cache_options"], cache);
}

#[test]
fn test_encrypted_reasoning_capability_rejection_is_not_retried_lossily() {
    let refusal = json!({"error": {
        "code": "invalid_request",
        "message": "Encrypted reasoning is not supported",
    }});
    let service = Service::with(StatusCode::BAD_REQUEST, &refusal);
    let options = ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    };
    let error = send(&client_of(&service), whole(hello(options))).unwrap_err();
    assert!(error.kind().is_chat_client());
    // The only request asked for it.
    let expected = json!(["reasoning.encrypted_content"]);
    assert_eq!(service.body()["include"], expected);
}

#[test]
fn test_prepare_messages_strips_function_call_under_storage() {
    let input = continued(&found_hotels());
    assert_eq!(types(&input), ["message", "function_call_output"]);
    assert_eq!(input[1]["call_id"], "call_1");
}

#[test]
fn test_prepare_messages_keeps_function_call_without_storage() {
    let input = stateless(&found_hotels());
    assert_eq!(
        types(&input),
        ["message", "function_call", "function_call_output"]
    );
    assert_eq!(input[1]["call_id"], "call_1");
    assert_eq!(input[1]["id"], "fc_server_issued");
    assert_eq!(input[2]["call_id"], "call_1");
}

fn found_hotels() -> Vec<Message> {
    let call = Content::function_call("call_1", "search_hotels", r#"{"city": "Paris"}"#);
    let call = call.with_property("fc_id", "fc_server_issued");
    vec![
        Message::user("search hotels in Paris"),
        crate::requests::assistant(vec![call]),
        Message::tool(vec![Content::function_result(
            "call_1",
            "Found 3 hotels in Paris",
        )]),
    ]
}

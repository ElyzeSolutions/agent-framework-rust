//! The JSON of all types.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, Annotation, Arguments, ChatResponse, ChatResponseUpdate,
    Content, FunctionResult, Message, Raw, UsageDetails,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{object, read, reread};

#[test]
fn test_ai_content_serialization() {
    for json in [
        json!({"type": "text", "text": "Hello, world!"}),
        json!({"type": "uri", "uri": "http://example.com", "media_type": "text/html"}),
        json!({"type": "function_call", "call_id": "1", "name": "example_function", "arguments": {}}),
        json!({"type": "function_result", "call_id": "1", "result": {}}),
        json!({"type": "file", "file_id": "file-123"}),
        json!({"type": "vector_store", "vector_store_id": "vs-789"}),
    ] {
        let content = read(json.clone());
        assert_eq!(content.type_name(), json["type"]);
        assert_contains(&serde_json::to_value(&content).unwrap(), &json);
        assert_eq!(reread(&content), content);
    }
}

/// Each value that `part` has is in `whole` too. `whole` can have more fields.
fn assert_contains(whole: &Value, part: &Value) {
    match (whole, part) {
        (Value::Object(whole), Value::Object(part)) => {
            for (name, value) in part {
                let found = whole.get(name).unwrap_or_else(|| panic!("no {name}"));
                assert_contains(found, value);
            }
        }
        (Value::Array(whole), Value::Array(part)) => {
            assert_eq!(whole.len(), part.len());
            for (whole, part) in whole.iter().zip(part) {
                assert_contains(whole, part);
            }
        }
        _ => assert_eq!(whole, part),
    }
}

/// In Rust the program takes a field out of the object, where Python has the argument `exclude`.
#[test]
fn test_comprehensive_to_dict_exclude_options() {
    let content = Content::text("Hello").with_property("prop", "val");
    let mut data = content.to_json();
    assert!(!data.contains_key("raw_representation"));
    assert_eq!(data["additional_properties"]["prop"], "val");
    assert!(data.remove("additional_properties").is_some());
    assert_eq!(
        Value::Object(data),
        json!({"type": "text", "text": "Hello"})
    );

    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 5)
        .with("custom_count", 10);
    assert_eq!(usage.get("input_token_count"), Some(5));
    assert_eq!(usage.get("custom_count"), Some(10));
}

#[test]
fn test_comprehensive_serialization_methods() {
    let content = read(json!({
        "type": "text",
        "text": "Hello world",
        "raw_representation": {"key": "value"},
        "additional_properties": {"prop": "val"},
        "annotations": null,
    }));
    assert_eq!(content.as_text(), Some("Hello world"));
    assert_eq!(content.raw.get::<Value>(), Some(&json!({"key": "value"})));
    assert_eq!(
        content.additional_properties,
        object(json!({"prop": "val"}))
    );
    let expected =
        json!({"type": "text", "text": "Hello world", "additional_properties": {"prop": "val"}});
    assert_eq!(Value::Object(content.to_json()), expected);

    let content = read(
        json!({"type": "function_result", "call_id": "call123", "result": "success",
        "additional_properties": {"meta": "data"}}),
    );
    let result = content.as_function_result().unwrap();
    assert_eq!(result.call_id, "call123");
    assert_eq!(result.text(), "success");
}

#[test]
fn test_content_roundtrip_preserves_compaction_annotation_dict() {
    let group = json!({"id": "group_2", "kind": "assistant_text", "index": 2,
        "has_reasoning": false, "token_count": null});
    let content = Content::text("Hello").with_property("_group", group.clone());
    assert_eq!(reread(&content).additional_properties["_group"], group);
}

/// Python can read the bytes of a file from an object. Here a program makes this content with [`Content::data`].
#[test]
fn test_content_from_dict_data_keeps_annotations_and_metadata() {
    let citation = Annotation::citation().with("title", "t");
    let mut content = Content::data(b"hello", "text/plain")
        .with_annotation(citation.clone())
        .with_property("origin", "upload");
    content.raw = Raw::new("provider-blob");

    assert_eq!(content.type_name(), "data");
    let uri = &content.as_media().unwrap().uri;
    assert_eq!(uri, "data:text/plain;base64,aGVsbG8=");
    assert_eq!(content.raw.get::<&str>(), Some(&"provider-blob"));
    let restored = reread(&content);
    assert_eq!(restored, content);
    assert_eq!(restored.annotations, Some(vec![citation]));
    let properties = object(json!({"origin": "upload"}));
    assert_eq!(restored.additional_properties, properties);
}

#[test]
fn test_content_from_dict_data_matches_other_types_on_metadata() {
    for mut json in [
        json!({"type": "data", "uri": "data:text/plain;base64,aGVsbG8=", "media_type": "text/plain"}),
        json!({"type": "uri", "uri": "https://example.com/x.png", "media_type": "image/png"}),
    ] {
        json["additional_properties"] = json!({"origin": "upload"});
        json["raw_representation"] = json!("provider-blob");
        let content = read(json);
        let properties = object(json!({"origin": "upload"}));
        assert_eq!(content.additional_properties, properties);
        let raw = content.raw.get::<Value>();
        assert_eq!(raw, Some(&json!("provider-blob")));
    }
}

#[test]
fn test_content_from_dict_via_json() {
    let content: Content =
        serde_json::from_str(r#"{"type": "text", "text": "Hello world"}"#).unwrap();
    assert_eq!(content.type_name(), "text");
    assert_eq!(content.as_text(), Some("Hello world"));
}

#[test]
fn test_content_from_dict_roundtrip_via_json() {
    let arguments = object(json!({"key": "value"}));
    let restored = reread(&Content::function_call(
        "call1",
        "my_func",
        arguments.clone(),
    ));
    let call = restored.as_function_call().unwrap();
    assert_eq!(call.call_id, "call1");
    assert_eq!(call.name, "my_func");
    assert_eq!(call.arguments, Some(Arguments::Map(arguments)));
}

#[test]
fn test_content_to_dict_exclude_none() {
    let content = Content::text("Hello");
    assert!(!content.to_json().contains_key("uri"));
    assert_eq!(content.to_json_with_nulls().get("uri"), Some(&Value::Null));
}

/// In Rust the program takes a field out of the object, where Python has the argument `exclude`.
#[test]
fn test_content_to_dict_exclude_fields() {
    let mut data = Content::text("Hello").to_json();
    assert_eq!(data.remove("text"), Some(json!("Hello")));
    assert!(!data.contains_key("text"));
    assert_eq!(data["type"], "text");
}

fn failed(call_id: &str, exception: &str) -> Content {
    let text = Content::text("Error: Function failed.");
    Content::from(FunctionResult {
        exception: Some(exception.into()),
        ..FunctionResult::new(call_id, vec![text])
    })
}

#[test]
fn test_function_result_exception_is_internal_by_default() {
    let diagnostic = "test-token-value at /srv/private/tool.py";
    let content = failed("call-1", diagnostic);
    let exception = |content: &Content| content.as_function_result().unwrap().exception.clone();
    assert_eq!(exception(&content).as_deref(), Some(diagnostic));
    assert_eq!(content.to_json()["exception"], "FunctionInvocationError");
    let with_nulls = content.to_json_with_nulls();
    assert_eq!(with_nulls["exception"], "FunctionInvocationError");

    let response = AgentResponse::new(vec![Message::tool(vec![content.clone()])]);
    let text = serde_json::to_string(&response).unwrap();
    assert!(!text.contains(diagnostic), "{text}");
    assert!(text.contains("FunctionInvocationError"), "{text}");

    let restored = reread(&content);
    let marker = Some("FunctionInvocationError");
    assert_eq!(exception(&restored).as_deref(), marker);
    assert_ne!(restored, failed("call-1", "different diagnostic"));

    let empty = failed("call-2", "");
    assert_eq!(empty.to_json()["exception"], "FunctionInvocationError");
}

#[test]
fn test_content_equality_compares_nested_raw_exception_diagnostics() {
    let nested = |exception| Content::function_result("outer", vec![failed("inner", exception)]);
    assert_eq!(nested("diagnostic-a"), nested("diagnostic-a"));
    assert_ne!(nested("diagnostic-a"), nested("diagnostic-b"));
}

#[test]
fn test_usage_content_serialization_with_details() {
    let content = read(json!({
        "type": "usage",
        "usage_details": {
            "type": "usage_details",
            "input_token_count": 10,
            "output_token_count": 20,
            "total_token_count": 30,
            "custom_count": 5,
        },
    }));
    let usage = content.as_usage().unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(10));
    assert_eq!(usage.get("custom_count"), Some(5));
    let data = serde_json::to_value(&content).unwrap();
    assert_eq!(data["usage_details"]["input_token_count"], 10);
}

/// Reads `json` as `T`, writes it, and reads it again. All fields must come back.
fn assert_round_trip<T>(type_name: &str, mut json: Value)
where
    T: DeserializeOwned + Serialize + PartialEq + std::fmt::Debug,
{
    let value: T = serde_json::from_value(json.clone()).unwrap();
    let data = serde_json::to_value(&value).unwrap();
    assert_eq!(data["type"], type_name);
    let object = json.as_object_mut().unwrap();
    object.remove("raw_representation");
    assert!(data.get("raw_representation").is_none());
    assert_contains(&data, &json);
    assert_eq!(serde_json::from_value::<T>(data).unwrap(), value);
}

#[test]
fn test_content_roundtrip_serialization() {
    let call =
        json!({"type": "function_call", "call_id": "call-1", "name": "test_func", "arguments": {}});
    let text = |text: &str| json!({"type": "text", "text": text});
    for json in [
        json!({"type": "text", "text": "Hello world", "raw_representation": "raw"}),
        json!({"type": "text_reasoning", "text": "Reasoning text", "raw_representation": "raw"}),
        json!({"type": "data", "uri": "data:text/plain;base64,dGVzdCBkYXRh"}),
        Value::Object(Content::data(b"test data", "text/plain").to_json()),
        json!({"type": "uri", "uri": "http://example.com", "media_type": "text/html"}),
        json!({"type": "hosted_file", "file_id": "file-123"}),
        json!({"type": "hosted_vector_store", "vector_store_id": "vs-789"}),
        json!({"type": "function_call", "call_id": "call-1", "name": "test_func", "arguments": {"arg": "val"}}),
        json!({"type": "function_result", "call_id": "call-1", "result": "success"}),
        json!({"type": "error", "message": "Error occurred", "error_code": "E001"}),
        json!({"type": "usage", "usage_details":
            {"type": "usage_details", "input_token_count": 10, "output_token_count": 20, "reasoning_tokens": 5}}),
        json!({"type": "function_approval_request", "id": "req-1", "function_call": call}),
        json!({"type": "function_approval_response", "id": "resp-1", "approved": true, "function_call": call}),
    ] {
        let type_name = json["type"].as_str().unwrap().to_owned();
        assert_round_trip::<Content>(&type_name, json);
    }

    assert_round_trip::<Message>(
        "message",
        json!({"role": "\u{1}", "contents": [text("Hello"), call],
            "message_id": "msg-123", "author_name": "User"}),
    );
    assert_round_trip::<ChatResponse>(
        "chat_response",
        json!({"type": "chat_response", "finish_reason": "\u{1}", "response_id": "resp-123", "model": "gpt-4",
            "messages": [{"type": "message", "role": "\u{1}", "contents": [text("Hello")]},
                {"type": "message", "role": "\u{1}", "contents": [text("Hi there")]}],
            "usage_details": {"type": "usage_details", "input_token_count": 10, "output_token_count": 20,
                "total_token_count": 30}}),
    );
    assert_round_trip::<ChatResponseUpdate>(
        "chat_response_update",
        json!({"contents": [text("Hello"), call], "role": "\u{1}", "finish_reason": "\u{1}",
            "message_id": "msg-123", "response_id": "resp-123"}),
    );
    assert_round_trip::<AgentResponse>(
        "agent_response",
        json!({"messages": [{"role": "\u{1}", "contents": [text("Question")]},
                {"role": "\u{1}", "contents": [text("Answer")]}], "response_id": "run-123",
            "usage_details": {"type": "usage_details", "input_token_count": 5, "output_token_count": 3,
                "total_token_count": 8}}),
    );
    assert_round_trip::<AgentResponseUpdate>(
        "agent_response_update",
        json!({"contents": [text("Streaming"), call], "role": "\u{1}", "message_id": "msg-123",
            "response_id": "run-123", "author_name": "Agent"}),
    );
}

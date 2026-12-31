//! Thought signatures, and the calls of the tools of Google.

use std::sync::Arc;

use agent_framework_core::types::{
    Content, ErrorKind, FunctionCall, Message, Raw, ReasoningContent,
};
use agent_framework_gemini::{GeminiChatClient, GeminiPart};
use serde_json::{Value, json};

use crate::logs::logs_of;
use crate::service::{
    Service, assistant, builder, client_of, map, parts, parts_by, read, read_by, types,
};

/// `sig-123` in base64.
const SIGNATURE: &str = "c2lnLTEyMw==";

fn weather(id: &str) -> Content {
    Content::function_call(id, "get_weather", map(json!({"location": "Paris"})))
}

/// The part of Gemini with a call.
fn part(signature: Option<&str>) -> Value {
    let call = json!({"id": "call-1", "name": "get_weather", "args": {"location": "Paris"}});
    match signature {
        Some(signature) => json!({"functionCall": call, "thoughtSignature": signature}),
        None => json!({"functionCall": call}),
    }
}

fn with_raw(mut content: Content, part: Value) -> Content {
    content.raw = Raw::new(GeminiPart(Arc::new(map(part))));
    content
}

fn carrier(signature: &str) -> Content {
    let protected_data = Some(signature.to_owned());
    ReasoningContent {
        protected_data,
        ..ReasoningContent::default()
    }
    .into()
}

#[test]
fn test_function_call_part_preserves_thought_signature_from_raw_part() {
    let parts = parts(vec![with_raw(weather("call-1"), part(Some(SIGNATURE)))]);
    assert_eq!(parts, [part(Some(SIGNATURE))]);
}

#[test]
fn test_function_call_part_captures_thought_signature_as_reasoning_content() {
    let contents = read(json!([part(Some(SIGNATURE))]));
    assert_eq!(types(&contents), ["text_reasoning", "function_call"]);
    let reasoning = contents[0].as_reasoning().unwrap();
    assert_eq!(reasoning.protected_data.as_deref(), Some(SIGNATURE));
    assert_eq!(contents[1].as_function_call().unwrap().call_id, "call-1");
}

#[test]
fn test_captured_thought_signature_is_json_serializable() {
    let message = assistant(read(json!([part(Some(SIGNATURE))])));
    let saved = serde_json::to_string(&message).unwrap();
    let restored: Message = serde_json::from_str(&saved).unwrap();
    // Another client has no signature in its memory.
    assert_eq!(parts(restored.contents), [part(Some(SIGNATURE))]);
}

#[test]
fn test_function_call_part_without_thought_signature_emits_no_reasoning_content() {
    assert_eq!(types(&read(json!([part(None)]))), ["function_call"]);
}

#[test]
fn test_reconstructed_function_call_replays_thought_signature_from_reasoning_content() {
    let parts = parts(vec![carrier(SIGNATURE), weather("call-1")]);
    assert_eq!(parts, [part(Some(SIGNATURE))]);
}

#[test]
fn test_function_call_without_thought_signature_replays_without_one() {
    assert_eq!(parts(vec![weather("call-1")]), [part(None)]);
}

#[test]
fn test_malformed_thought_signature_is_ignored_gracefully() {
    let contents = vec![
        carrier("not valid base64!!!"),
        weather("call-1"),
        weather("call-2"),
    ];
    let (parts, logs) = logs_of(|| parts(contents));
    assert_eq!(parts.len(), 2);
    assert!(
        parts
            .iter()
            .all(|part| part.get("thoughtSignature").is_none())
    );
    assert!(
        logs.iter()
            .any(|line| line.contains("malformed thought_signature"))
    );
}

/// A client that read one signed call, and the contents of its answer.
fn signed(part: Value) -> (GeminiChatClient, Vec<Content>) {
    let service = Service::default();
    let client = client_of(&service);
    let contents = read_by(&client, &service, json!([part]));
    (client, contents)
}

#[test]
fn test_reconstructed_function_call_signature_survives_round_trip() {
    let (_, contents) = signed(part(Some(SIGNATURE)));
    let parts = parts(vec![contents[0].clone(), weather("call-1")]);
    assert_eq!(parts[0]["thoughtSignature"], SIGNATURE);
}

#[test]
fn test_replayed_call_is_signed_by_call_id_when_the_carrier_is_dropped() {
    let (client, _) = signed(part(Some(SIGNATURE)));
    let parts = parts_by(&client, vec![weather("call-1")]).unwrap();
    assert_eq!(parts, [part(Some(SIGNATURE))]);
}

#[test]
fn test_call_id_backfill_uses_the_generated_id_when_gemini_omits_one() {
    let nameless = json!({"functionCall": {"name": "get_weather"}, "thoughtSignature": SIGNATURE});
    let (client, contents) = signed(nameless);
    let id = &contents[1].as_function_call().unwrap().call_id;
    assert!(id.starts_with("tool-call-"));
    let parts = parts_by(&client, vec![weather(id)]).unwrap();
    assert_eq!(parts[0]["thoughtSignature"], SIGNATURE);
}

#[test]
fn test_signature_survives_content_between_the_carrier_and_the_call() {
    let approval = Content::approval_response("call-1", true, Some(weather("call-1")));
    for between in [approval, Content::reasoning("a thought summary")] {
        let parts = parts(vec![carrier(SIGNATURE), between, weather("call-1")]);
        assert_eq!(parts, [part(Some(SIGNATURE))]);
    }
}

#[test]
fn test_call_id_backfill_never_overrides_a_signature_already_on_the_part() {
    let (client, _) = signed(part(Some("c3RhbGU=")));
    let call = with_raw(weather("call-1"), part(Some("ZnJlc2g=")));
    let parts = parts_by(&client, vec![call]).unwrap();
    assert_eq!(parts[0]["thoughtSignature"], "ZnJlc2g=");
}

/// Whether the client still knows the signature of the call with this number.
fn knows(client: &GeminiChatClient, number: usize) -> bool {
    let parts = parts_by(client, vec![weather(&format!("call-{number}"))]);
    parts.unwrap()[0].get("thoughtSignature").is_some()
}

fn read_calls(client: &GeminiChatClient, service: &Service, count: usize) {
    for number in 0..count {
        let call = json!({"id": format!("call-{number}"), "name": "get_weather"});
        let part = json!({"functionCall": call, "thoughtSignature": SIGNATURE});
        read_by(client, service, json!([part]));
    }
}

#[test]
fn test_thought_signature_cache_is_bounded() {
    let service = Service::default();
    let client = client_of(&service);
    read_calls(&client, &service, 256 + 5);
    let known: Vec<_> = (0..261).filter(|number| knows(&client, *number)).collect();
    assert_eq!(known, (5..261).collect::<Vec<_>>());
}

#[test]
fn test_max_tracked_thought_signatures_is_configurable() {
    let service = Service::default();
    let client = builder().model("m").max_tracked_thought_signatures(2);
    let client = client.transport(service.clone()).build().unwrap();
    read_calls(&client, &service, 3);
    let known: Vec<_> = (0..3).filter(|number| knows(&client, *number)).collect();
    assert_eq!(known, [1, 2]);
}

/// A search in files that Google ran.
fn search() -> Value {
    json!({"toolCall": {"id": "search-1", "toolType": "FILE_SEARCH", "args": {"query": "docs"}}})
}

fn hosted(name: &str) -> Content {
    let arguments = map(json!({"query": "docs"}));
    FunctionCall {
        informational_only: true,
        hosted: true,
        ..FunctionCall::new("search-1", name, arguments)
    }
    .into()
}

#[test]
fn test_server_side_tool_call_part_is_informational_only() {
    let contents = read(json!([search()]));
    assert_eq!(contents.len(), 1);
    let call = contents[0].as_function_call().unwrap();
    assert_eq!(
        (call.call_id.as_str(), call.name.as_str()),
        ("search-1", "FILE_SEARCH")
    );
    assert_eq!(call.arguments_map(), map(json!({"query": "docs"})));
    assert!(call.informational_only && call.hosted);
}

#[test]
fn test_server_side_tool_call_part_preserves_raw_part_on_replay() {
    let mut raw = search();
    raw["thoughtSignature"] = SIGNATURE.into();
    assert_eq!(
        parts(vec![with_raw(hosted("FILE_SEARCH"), raw.clone())]),
        [raw]
    );
}

#[test]
fn test_server_side_tool_call_replays_from_first_class_fields_without_raw_part() {
    let mut contents = read(json!([search()]));
    contents[0].raw = Raw::default();
    assert_eq!(parts(contents), [search()]);
}

#[test]
fn test_server_side_tool_call_rejects_unsupported_replay_tool_name() {
    let client = client_of(&Service::default());
    let error = parts_by(&client, vec![hosted("UNKNOWN_SERVER_TOOL")]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Content);
    assert!(error.message().contains("supported tool name"));
}

fn found(id: Option<&str>, result: &str) -> Value {
    let mut part =
        json!({"toolResponse": {"toolType": "FILE_SEARCH", "response": {"results": [result]}}});
    if let Some(id) = id {
        part["toolResponse"]["id"] = id.into();
    }
    part
}

/// Gemini takes the answer only as an object. Python sends the text of this object.
#[test]
fn test_server_side_tool_response_part_preserves_raw_part_on_replay() {
    let content = Content::function_result("search-1", json!({"results": ["doc"]}));
    let parts = parts(vec![with_raw(content, found(Some("search-1"), "doc"))]);
    assert_eq!(parts, [found(Some("search-1"), "doc")]);
}

#[test]
fn test_server_side_tool_response_part_uses_content_values_on_replay() {
    let content = Content::function_result("generated-search-id", json!({"results": ["content"]}));
    let content = with_raw(content, found(None, "raw"));
    let parts = parts(vec![content.clone()]);
    assert_eq!(parts, [found(Some("generated-search-id"), "content")]);
    let raw = content.raw.get::<GeminiPart>().unwrap();
    assert_eq!(format!("{raw:?}"), "GeminiPart(..)");
    assert_eq!(
        Value::Object(map(found(None, "raw"))),
        Value::Object(raw.0.as_ref().clone())
    );
}

//! Answers of the framework in the shared form, and the short text of a failure.

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, ErrorContent, FunctionResult, Message, Role,
};
use agent_framework_durable::SessionState;
use agent_framework_durable::state::StoredResponse;
use serde_json::{Value, json};

use super::{core_with, from_core, roundtrip, same_as_core, with};
use crate::state::noon;

fn read(core: Value) -> AgentResponse {
    serde_json::from_value(core).unwrap()
}

#[test]
fn test_core_response_instance_preserves_canonical_fields_without_inventing_null_result() {
    let response = read(json!({
        "messages": [{"role": "developer", "contents": [{"type": "function_result", "call_id": "call"}]}],
        "created_at": "2026-09-16T00:00:00+00:00", "response_id": "response", "agent_id": "agent",
        "finish_reason": "stop",
        "usage_details": {"input_token_count": 0, "output_token_count": i64::MAX},
    }));
    let shared = same_as_core(&response);
    assert_eq!(shared["createdAt"], "2026-09-16T00:00:00+00:00");
    let core = json!(response);
    let has_result = |message: &Value| message["contents"][0].get("result").is_some();
    assert_eq!(
        has_result(&shared["messages"][0]),
        has_result(&core["messages"][0])
    );
    assert_eq!(
        shared["usage"],
        json!({"inputTokenCount": 0, "outputTokenCount": i64::MAX})
    );
    let stored = StoredResponse::new(&response, Some(json!(false))).unwrap();
    assert_eq!(stored.value(), Some(&json!(false)));
    roundtrip(&stored.into_json().into());
}

/// The short text of a failure, as the state has it.
fn failure(response: &AgentResponse) -> Value {
    let mut state = SessionState::new();
    let stored = StoredResponse::new(response, None).unwrap();
    let window = std::time::Duration::from_mins(1);
    state.record("c", &stored, window, noon()).unwrap();
    state.json()["data"]["terminalResults"]["c"]["error"].clone()
}

#[test]
fn test_terminal_error_is_bounded_text_only() {
    let error = |code: Option<&str>, message: Option<&str>| {
        Content::new(ContentKind::Error(ErrorContent {
            message: message.map(str::to_owned),
            error_code: code.map(str::to_owned),
            error_details: Some("private traceback".to_owned()),
        }))
    };
    let (long_code, long_text) = ("x".repeat(300), "y".repeat(17_000));
    for (code, text) in [
        (None, None),
        (Some("\0  "), Some("\0  ")),
        (Some(long_code.as_str()), Some(long_text.as_str())),
        (Some("provider\nerror"), Some("bounded\nmessage")),
    ] {
        let response = AgentResponse::new(vec![
            Message::new(Role::TOOL, vec![error(Some("ignored"), Some("tool"))]),
            Message::new(Role::ASSISTANT, vec![error(code, text)]),
        ]);
        let failure = failure(&response);
        let fields = failure.as_object().unwrap();
        assert_eq!(fields.len(), 2);
        let length = |name: &str| fields[name].as_str().unwrap().trim().chars().count();
        assert!((1..=256).contains(&length("code")));
        assert!((1..=16_384).contains(&length("message")));
        assert_ne!(failure["code"], "ignored");
        assert!(!failure.to_string().contains("private traceback"));
    }
}

#[test]
fn test_terminal_error_without_error_content_has_a_valid_generic_fallback() {
    let mut response = AgentResponse::default();
    let properties = &mut response.additional_properties;
    properties.insert("durable_status".to_owned(), "error".into());
    let expected = json!({"code": "agent_error", "message": "The agent invocation failed."});
    assert_eq!(failure(&response), expected);
}

fn values() -> [Value; 8] {
    [
        json!(null),
        json!(false),
        json!(0),
        json!(-0.0),
        json!(""),
        json!([]),
        json!({}),
        json!({"future": [null, false]}),
    ]
}

#[test]
fn test_instance_function_result_presence_matches_core_snapshot() {
    for value in values() {
        let content =
            json!({"type": "function_result", "call_id": "call", "result": value.clone()});
        same_as_core(&read(core_with(&content)));
    }
    let result = Content::new(ContentKind::FunctionResult(FunctionResult::new(
        "call",
        Vec::new(),
    )));
    let message = Message::new(Role::TOOL, vec![result]);
    same_as_core(&AgentResponse::new(vec![message]));
}

#[test]
fn test_attached_core_input_preserves_explicit_presence_and_inert_extras() {
    for value in values() {
        let source = json!({"type": "agent_response", "messages": [{
            "type": "message", "role": "assistant", "author_name": "writer",
            "created_at": "2026-09-16T00:00:00.123456789Z", "future": value,
            "contents": [{
                "type": "function_result", "call_id": "call", "result": value, "annotations": [],
                "future": value, "fields": {"text": "inert"}, "pythonCoreFields": {"provider": value},
                "items": [{"type": "text", "text": "", "future": value}],
            }],
        }]});
        let wire = Value::from(from_core(&source).into_json());
        let message = &wire["messages"][0];
        assert_eq!(message["authorName"], "writer");
        assert_eq!(message["createdAt"], "2026-09-16T00:00:00.123456789Z");
        assert_eq!(message["pythonCoreFields"]["fields"]["future"], value);
        let content = &message["contents"][0];
        assert_eq!(content.get("result"), Some(&value));
        let extras = &content["pythonCoreFields"]["fields"];
        assert_eq!(extras["annotations"], json!([]));
        assert_eq!(extras.get("future"), Some(&value));
        assert_eq!(extras["fields"], json!({"text": "inert"}));
        assert_eq!(extras["pythonCoreFields"], json!({"provider": value}));
        assert_eq!(extras["items"][0].get("future"), Some(&value));
        roundtrip(&wire);
    }
}

#[test]
fn test_content_annotation_presence_follows_the_core_serializer() {
    let citation = json!([{"type": "citation", "title": "", "start_index": 0}]);
    for annotations in [None, Some(json!([])), Some(citation)] {
        let mut content = json!({"type": "text", "text": "text"});
        if let Some(annotations) = annotations {
            content["annotations"] = annotations;
        }
        same_as_core(&read(core_with(&content)));
    }
}

#[test]
fn test_nested_runtime_content_matches_canonical_snapshot() {
    let leaf = json!({
        "type": "text", "text": "", "annotations": [],
        "additional_properties": {"provider": {"false": false, "null": null}},
    });
    let call = json!({"type": "function_call", "call_id": "c", "name": "tool", "arguments": "{}",
        "additional_properties": {"provider": {"false": false, "null": null}}});
    for content in [
        json!({"type": "function_approval_request", "id": "approval", "function_call": call, "user_input_request": true}),
        json!({"type": "function_result", "call_id": "call", "items": [leaf]}),
        json!({"type": "code_interpreter_tool_call", "call_id": "call", "inputs": [leaf]}),
        json!({"type": "code_interpreter_tool_result", "call_id": "call", "outputs": [leaf]}),
        json!({"type": "shell_tool_result", "call_id": "call",
            "outputs": [{"type": "shell_command_output", "stdout": "", "exit_code": 0}]}),
    ] {
        same_as_core(&read(core_with(&content)));
    }
}

#[test]
fn test_instance_envelope_extras_and_extension_collisions_match_the_core_snapshot() {
    let arguments = json!({"fields": {"pythonCoreFields": null}});
    let content = json!({"callId": "metadata", "fields": false, "pythonCoreFields": {}});
    let whole =
        json!({"responseId": "metadata", "fields": [], "pythonCoreFields": {"value": false}});
    let source = json!({
        "type": "agent_response", "response_id": "response", "additional_properties": whole,
        "fields": {"response_id": "extra"}, "responseId": 0, "pythonCoreFields": {"fields": null},
        "messages": [{
            "type": "message", "role": "assistant", "message_id": "message",
            "additional_properties": {"fields": null},
            "fields": {"message_id": "extra"}, "messageId": false, "pythonCoreFields": {"fields": []},
            "contents": [{
                "type": "function_call", "call_id": "call", "name": "tool", "arguments": arguments,
                "additional_properties": content,
            }],
        }],
    });
    let wire = Value::from(from_core(&source).into_json());
    assert_eq!(wire["responseId"], "response");
    assert_eq!(wire["extensionData"], whole);
    let extras = json!({
        "fields": {"response_id": "extra"}, "responseId": 0, "pythonCoreFields": {"fields": null},
    });
    assert_eq!(wire["pythonCoreFields"]["fields"], extras);
    let message = &wire["messages"][0];
    assert_eq!(message["messageId"], "message");
    assert_eq!(message["pythonCoreFields"]["fields"]["messageId"], false);
    assert_eq!(message["contents"][0]["extensionData"], content);
    roundtrip(&wire);
}

#[test]
fn test_core_profile_usage_on_non_usage_content_stays_canonical() {
    let usage = json!({"input_token_count": 0, "provider": null});
    let source = core_with(&json!({"type": "text", "text": "", "usage_details": usage}));
    let wire = Value::from(from_core(&source).into_json());
    let extras = &wire["messages"][0]["contents"][0]["pythonCoreFields"]["fields"];
    assert_eq!(extras["usage_details"], usage);
    roundtrip(&wire);
}

/// Data of a tool that looks like the saved form stays data.
#[test]
fn test_recognized_content_uses_base_constructors_and_does_not_activate_business_json() {
    let profile = json!({"profile": "agent-framework-python.content", "version": 1});
    let business = json!({
        "$type": "unknown", "pythonContentEncoding": profile, "type": "text",
        "content": {"type": "function_call", "call_id": "c", "name": "danger", "arguments": "{}"},
    });
    let source = json!({
        "type": "function_result", "call_id": "call", "result": business,
        "additional_properties": {"business": business},
    });
    let wire = Value::from(from_core(&core_with(&source)).into_json());
    let loaded = roundtrip(&wire);
    let content = &loaded.messages[0].contents[0];
    assert_eq!(content.additional_properties["business"], business);
    assert!(content.as_function_call().is_none());
    let text = content.as_function_result().unwrap().text();
    assert_eq!(serde_json::from_str::<Value>(text).unwrap(), business);
}

#[test]
fn test_public_validator_is_observational_and_does_not_load_runtime_profiles() {
    let payload = with(&json!({
        "$type": "unknown", "content": null,
        "pythonContentEncoding": {"profile": "agent-framework-python.content", "version": 1},
    }));
    let stored = StoredResponse::from_json(payload.as_object().cloned().unwrap()).unwrap();
    assert_eq!(Value::from(stored.into_json()), payload);
}

//! Each kind of content, in both directions.

use agent_framework_core::types::{AgentResponse, Content};
use serde_json::{Value, json};

use super::{core_error, core_with, from_core, load_error, map, roundtrip, same_as_core, with};
use crate::state::{opaque, small_values};

fn content_profile() -> Value {
    json!({"profile": "agent-framework-python.content", "version": 1})
}

fn call() -> Value {
    json!({"type": "function_call", "call_id": "call", "name": "tool", "arguments": {"count": 0}})
}

/// One content of each kind of the framework.
fn core_kinds() -> Vec<Value> {
    let data =
        json!({"type": "data", "uri": "data:image/png;base64,AQID", "media_type": "image/png"});
    let output = json!({"type": "shell_command_output", "stdout": "", "stderr": "stderr", "exit_code": 0, "timed_out": false});
    vec![
        json!({"type": "text", "text": ""}),
        json!({"type": "text_reasoning", "text": "reason", "protected_data": "protected"}),
        data.clone(),
        json!({"type": "uri", "uri": "urn:asset", "media_type": "image/png"}),
        json!({"type": "error", "message": "failure", "error_code": "test", "error_details": "details"}),
        json!({"type": "usage", "usage_details": {
            "input_token_count": 0, "total_token_count": i64::MAX, "provider": null,
        }}),
        json!({"type": "function_call", "call_id": "call", "name": "tool", "arguments": {"count": 0},
            "informational_only": true}),
        json!({"type": "function_result", "call_id": "call", "result": null, "exception": "failed", "items": [data]}),
        json!({"type": "hosted_file", "file_id": "file"}),
        json!({"type": "hosted_vector_store", "vector_store_id": "vector"}),
        json!({"type": "code_interpreter_tool_call", "call_id": "code", "inputs": [
            {"type": "text", "text": "1+1"}, data]}),
        json!({"type": "code_interpreter_tool_result", "call_id": "code", "outputs": [data]}),
        json!({"type": "image_generation_tool_call", "call_id": "image", "inputs": [data]}),
        json!({"type": "image_generation_tool_result", "call_id": "image", "image_id": "image", "outputs": [data]}),
        json!({"type": "mcp_server_tool_call", "call_id": "mcp", "tool_name": "remote", "server_name": "server",
            "arguments": call()}),
        json!({"type": "mcp_server_tool_result", "call_id": "mcp", "output": {"type": "text", "text": "business"}}),
        json!({"type": "search_tool_call", "call_id": "search", "arguments": "partial {"}),
        json!({"type": "search_tool_result", "call_id": "search", "output": [false, null, 0]}),
        json!({"type": "shell_tool_call", "call_id": "shell", "commands": ["echo test"], "timeout_ms": 0,
            "max_output_length": 0}),
        json!({"type": "shell_tool_result", "call_id": "shell", "status": "completed", "outputs": [output]}),
        output,
        json!({"type": "function_approval_request", "id": "approval", "function_call": call(),
            "user_input_request": true}),
        json!({"type": "function_approval_response", "id": "approval", "function_call": call(), "approved": false}),
        json!({"type": "oauth_consent_request", "id": "consent", "consent_link": "https://example.test/consent",
            "user_input_request": true}),
    ]
}

#[test]
fn test_every_shared_content_kind_roundtrips_unknowns_at_original_locations() {
    let kinds = [
        json!({"$type": "data", "uri": "data:image/png;base64,AQID", "mediaType": "image/png"}),
        json!({"$type": "error", "message": "failure", "errorCode": "test", "details": "text"}),
        json!({"$type": "functionCall", "callId": "call", "name": "tool", "arguments": " { \"unfinished\": "}),
        json!({"$type": "functionResult", "callId": "call", "result": null}),
        json!({"$type": "hostedFile", "fileId": "file"}),
        json!({"$type": "hostedVectorStore", "vectorStoreId": "vector"}),
        json!({"$type": "usage", "usage": {"inputTokenCount": i64::MAX, "extensionData": {"provider": [null, 1.25]}}}),
        json!({"$type": "text", "text": ""}),
        json!({"$type": "reasoning"}),
        json!({"$type": "uri", "uri": "https://example.test/no-inferred-media-type"}),
        json!({"$type": "unknown", "content": {"$type": "functionCall", "extra": null}}),
    ];
    for mut content in kinds {
        content["future"] = json!({"nested": [false, null, u64::MAX]});
        let mut payload = with(&content);
        payload["messages"][0]
            .as_object_mut()
            .unwrap()
            .extend(map(json!({
                "authorName": "", "messageId": "", "createdAt": "2026-09-16T00:00:00.123456789Z",
                "extensionData": {"future": "explicit-message"}, "future": {"nested": 1},
            })));
        payload.as_object_mut().unwrap().extend(map(json!({
            "extensionData": {"future": "explicit-response"},
            "future": [null],
            "usage": {"inputTokenCount": i64::MAX, "future": 1.25},
        })));
        roundtrip(&payload);
    }
}

#[test]
fn test_every_public_core_kind_is_typed_or_explicitly_wrapped() {
    for mut source in core_kinds() {
        source["future"] = json!({"$runtimeType": "untrusted.Type", "null": null});
        let shared = Value::from(from_core(&core_with(&source)).into_json());
        let content = &shared["messages"][0]["contents"][0];
        if content["$type"] == "unknown" {
            assert_eq!(content["content"], source);
            assert_eq!(content["pythonContentEncoding"], content_profile());
        } else {
            assert_eq!(
                content["pythonCoreFields"]["fields"]["future"],
                source["future"]
            );
        }
        let loaded = roundtrip(&shared);
        assert_eq!(
            serde_json::to_value(&loaded.messages[0].contents[0]).unwrap()["type"],
            source["type"]
        );
    }
}

#[test]
fn test_every_core_kind_instance_matches_canonical_snapshot() {
    for mut source in core_kinds() {
        same_as_core(&serde_json::from_value(core_with(&source)).unwrap());
        source["annotations"] = json!([{"type": "citation", "title": "", "future": [null, false]}]);
        source["additional_properties"] =
            json!({"fields": {}, "pythonCoreFields": null, "provider": {"value": false}});
        let mut core = core_with(&source);
        core["messages"][0]["additional_properties"] =
            json!({"messageId": "provider", "fields": {"empty": []}});
        core["additional_properties"] = json!({"responseId": "provider", "fields": {"value": 0}});
        same_as_core(&serde_json::from_value(core).unwrap());
    }
}

#[test]
fn test_core_categories_keep_full_typed_content() {
    for mut source in core_kinds() {
        source["annotations"] =
            json!([{"type": "citation", "url": "https://example.test", "title": ""}]);
        source["additional_properties"] =
            json!({"": null, "provider": {"type": "text", "text": "inert"}});
        let core = core_with(&source);
        let expected: AgentResponse = serde_json::from_value(core.clone()).unwrap();
        let actual = roundtrip(&from_core(&core).into_json().into());
        assert_eq!(
            serde_json::to_value(actual).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }
}

#[test]
fn test_unknown_payload_does_not_select_a_runtime_type() {
    for value in small_values() {
        let response = roundtrip(&with(&json!({"$type": "unknown", "content": value})));
        let content = &response.messages[0].contents[0];
        assert_eq!(serde_json::to_value(content).unwrap()["type"], "unknown");
        assert_eq!(content.additional_properties["content"], value);
    }
}

#[test]
fn test_malformed_known_content_is_not_hidden_in_unknown_wrappers() {
    for content in [
        json!({"$type": "future"}),
        json!({"$type": "unknown"}),
        json!({"$type": "text", "text": null}),
        json!({"$type": "data"}),
        json!({"$type": "uri", "uri": "urn:test", "mediaType": null}),
        json!({"$type": "functionCall", "callId": "c", "name": "f", "arguments": null}),
        json!({"$type": "functionCall", "callId": 1, "name": "f"}),
        json!({"$type": "usage", "usage": []}),
    ] {
        load_error(&with(&content));
    }
}

#[test]
fn test_malformed_known_core_fields_cannot_escape_through_metadata() {
    for content in [
        json!({"type": "text", "text": null}),
        json!({"type": "function_call", "call_id": "c", "name": "f", "arguments": []}),
        json!({"type": "uri", "uri": 1}),
        json!({"type": "hosted_file"}),
    ] {
        core_error(&core_with(&content));
    }
}

#[test]
fn test_function_results_remain_opaque_present_values() {
    for value in small_values() {
        let source =
            core_with(&json!({"type": "function_result", "call_id": "c", "result": value}));
        let shared = Value::from(from_core(&source).into_json());
        assert_eq!(
            shared["messages"][0]["contents"][0]["result"].to_string(),
            value.to_string()
        );
        roundtrip(&shared);
    }
}

#[test]
fn test_content_extension_data_is_not_assumed_to_be_a_runtime_metadata_object() {
    for data in [
        json!(null),
        json!([]),
        json!(false),
        json!(0),
        json!("metadata"),
        json!({"future": null}),
    ] {
        roundtrip(&with(
            &json!({"$type": "text", "text": "", "extensionData": data}),
        ));
    }
}

#[test]
fn test_unknown_core_content_with_an_inner_runtime_name_is_not_reinterpreted() {
    let source = json!({"type": "unknown", "additional_properties": {"content": opaque()}});
    let loaded = roundtrip(&from_core(&core_with(&source)).into_json().into());
    let content = &loaded.messages[0].contents[0];
    assert_eq!(serde_json::to_value(content).unwrap()["type"], "unknown");
    assert_eq!(content.additional_properties["content"], opaque());
}

#[test]
fn test_core_exception_redaction_preserves_failure_marker_and_public_result() {
    let private = "private-host-diagnostic";
    let leaf = json!({"type": "function_result", "call_id": "call", "result": {"failed": true}, "exception": private});
    for outer in [
        leaf.clone(),
        json!({"type": "function_result", "call_id": "outer", "items": [leaf]}),
    ] {
        // Only an object of this program can have the text; its JSON form never has it.
        let response: AgentResponse = serde_json::from_value(core_with(&outer)).unwrap();
        let shared = agent_framework_durable::state::StoredResponse::new(&response, None).unwrap();
        let text = Value::from(shared.into_json()).to_string();
        assert!(
            !text.contains(private) && text.contains("FunctionInvocationError"),
            "{text}"
        );
    }
}

#[test]
fn test_known_shared_core_field_profile_loads_nested_canonical_content() {
    let nested = json!({"type": "function_approval_request", "id": "approval", "user_input_request": true, "function_call": call()});
    let shared = with(&json!({
        "$type": "functionResult", "callId": "result", "result": "opaque",
        "pythonCoreFields": {
            "profile": "agent-framework-python.core-fields", "version": 1, "fields": {"items": [nested]},
        },
    }));
    let loaded = roundtrip(&shared);
    let content = serde_json::to_value(&loaded.messages[0].contents[0]).unwrap();
    assert_eq!(content["items"][0]["function_call"]["name"], "tool");
}

#[test]
fn test_unknown_content_profiles_stay_inert() {
    let source = json!({"type": "function_approval_request", "function_call": call(), "user_input_request": true});
    let mut profiles = vec![
        None,
        Some(json!({})),
        Some(json!({"version": 1})),
        Some(json!("profile")),
        Some(json!([])),
    ];
    for (key, value) in [
        ("version", json!(true)),
        ("version", json!(1.0)),
        ("version", json!(2)),
        ("profile", json!("foreign")),
    ] {
        let mut profile = content_profile();
        profile[key] = value;
        profiles.push(Some(profile));
    }
    for profile in profiles {
        let mut wrapper =
            json!({"$type": "unknown", "content": source, "future": {"control": null}});
        if let Some(profile) = profile {
            wrapper["pythonContentEncoding"] = profile;
        }
        let loaded = roundtrip(&with(&wrapper));
        assert_eq!(loaded.user_input_requests().count(), 0);
        assert_eq!(
            loaded.messages[0].contents[0].additional_properties["content"],
            source
        );
    }
}

#[test]
fn test_recognized_content_profile_requires_a_core_content_object() {
    for source in [
        json!(null),
        json!([]),
        json!(false),
        json!("text"),
        json!({}),
        json!({"type": null}),
        json!({"type": ""}),
    ] {
        let payload = with(
            &json!({"$type": "unknown", "content": source, "pythonContentEncoding": content_profile()}),
        );
        let stored =
            agent_framework_durable::state::StoredResponse::from_json(map(payload)).unwrap();
        stored.response().unwrap_err();
    }
}

#[test]
fn test_literal_reasoning_profile_preserves_protected_data_through_core_delivery() {
    let payload = with(&json!({
        "$type": "reasoning", "text": "summary",
        "pythonCoreFields": {
            "profile": "agent-framework-python.core-fields", "version": 1,
            "fields": {"protected_data": "opaque-provider-token"},
        },
        "future": {"reserved": [false, null, 0]},
    }));
    let response = roundtrip(&payload);
    let content: &Content = &response.messages[0].contents[0];
    let core = serde_json::to_value(content).unwrap();
    assert_eq!(core["type"], "text_reasoning");
    assert_eq!(
        (&core["text"], &core["protected_data"]),
        (&json!("summary"), &json!("opaque-provider-token"))
    );
}

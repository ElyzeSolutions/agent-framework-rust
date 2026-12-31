//! The saved conversation: each field stays as it was written, and a message has only what somebody wrote into it.

use agent_framework_core::types::{AgentResponse, ContentKind, JsonMap, Message};
use agent_framework_durable::SessionState;
use serde_json::{Value, json};

use crate::history::{answer, check_quiet, loaded, message, names, rows, work};
use crate::retention::now;
use crate::state::{empty, map, opaque, read, refused};

const FIXTURES: [&str; 3] = [
    include_str!("../data/fixtures/shared-durable-agent-state-2.0-lossless.json"),
    include_str!("../data/fixtures/shared-durable-agent-state-2.0-pruned.json"),
    include_str!("../data/fixtures/shared-durable-agent-state-2.0.json"),
];

/// Each kind of content with the fields that it needs.
fn contents() -> Vec<Value> {
    vec![
        json!({"$type": "data", "uri": "data:application/octet-stream;base64,AQID"}),
        json!({"$type": "error", "details": null}),
        json!({"$type": "functionCall", "callId": "c", "name": "f", "arguments": " { \"partial\": "}),
        json!({"$type": "functionResult", "callId": "c"}),
        json!({"$type": "hostedFile", "fileId": "f"}),
        json!({"$type": "hostedVectorStore", "vectorStoreId": "v"}),
        json!({"$type": "usage", "usage": {
            "inputTokenCount": i64::MAX, "extensionData": {"opaque": [null]}, "future": false,
        }}),
        json!({"$type": "text", "text": ""}),
        json!({"$type": "reasoning"}),
        json!({"$type": "uri", "uri": "urn:test"}),
        json!({"$type": "unknown", "content": null}),
    ]
}

/// A state with one entry.
fn with(entry: &Value) -> Value {
    let mut raw = empty("2.0.0");
    raw["data"]["conversationHistory"] = json!([entry]);
    raw
}

/// A state with one message.
fn saying(message: &Value) -> Value {
    with(&json!({"$type": "response", "messages": [message]}))
}

fn first(state: &SessionState) -> Message {
    let entry = state.entries().next().unwrap();
    entry.messages().unwrap().remove(0)
}

/// The state of a conversation that got this message, and its JSON.
fn saved(message: Message) -> (SessionState, Value) {
    let mut state = SessionState::new();
    let answer = AgentResponse {
        messages: vec![message],
        ..AgentResponse::default()
    };
    state.add_response("turn", &answer, now()).unwrap();
    let row = rows(&state).remove(0);
    (state, row)
}

#[test]
fn test_missing_fields_stay_missing_without_fabricated_time() {
    for kind in ["request", "response", "errorResponse", "compaction"] {
        for fields in [
            json!({}),
            json!({"messages": []}),
            json!({"messages": [{"role": "assistant"}]}),
        ] {
            let mut entry = map(fields);
            entry.insert("$type".into(), kind.into());
            entry.insert("future".into(), json!({"presentNull": null}));
            entry.insert("extensionData".into(), json!({}));
            let raw = with(&entry.into());
            let state = read(&raw);
            assert_eq!(state.entries().next().unwrap().created_at(), None);
            assert_eq!(Value::Object(state.into_json()), raw);
        }
    }
}

#[test]
fn test_known_content_fields_and_arbitrary_extension_siblings() {
    let extensions = [
        json!(null),
        json!(false),
        json!(0),
        json!("opaque"),
        json!([]),
        json!({"future": null}),
    ];
    for content in contents() {
        for extension in &extensions {
            let mut content = content.clone();
            content["extensionData"] = extension.clone();
            content["future"] = json!([null, 0]);
            let raw = with(&json!({
                "$type": "response",
                "createdAt": "2026-09-16T01:00:00.123456789+01:00",
                "future": [false, null],
                "usage": {
                    "inputTokenCount": 0, "future": {"x": null}, "extensionData": {"provider": [1.25]},
                },
                "messages": [{
                    "role": "assistant", "messageId": "", "authorName": "",
                    "createdAt": "2026-09-16t00:00:00.123456789z",
                    "extensionData": {}, "future": {"x": null}, "contents": [content],
                }],
            }));
            let state = read(&raw);
            assert_eq!(first(&state).contents.len(), 1, "{content}");
            assert_eq!(Value::Object(state.into_json()), raw);
        }
    }
}

#[test]
fn test_shared_fixture_transcripts_without_root_dependency() {
    for text in FIXTURES {
        let raw: Value = serde_json::from_str(text).unwrap();
        let state = read(&raw);
        let entries = state.entries().map(|entry| entry.json().clone());
        assert_eq!(
            json!(entries.collect::<Vec<_>>()),
            raw["data"]["conversationHistory"]
        );
        for entry in state.entries() {
            entry.messages().unwrap();
        }
    }
}

#[test]
fn test_mutations_override_shadow_without_normalizing_unrelated_fields() {
    let mut raw = with(&json!({
        "$type": "request",
        "createdAt": "2026-09-16T00:00:00.123456789Z",
        "responseSchema": {"properties": {}},
        "future": true,
        "messages": [
            {
                "role": "user", "messageId": "one", "createdAt": "2026-09-16T00:00:00.123456789Z",
                "contents": [
                    {"$type": "text", "text": "before", "future": [null]},
                    {"$type": "error", "details": {"nested": [1]}},
                ],
            },
            {
                "role": "user", "messageId": "two", "future": 1.5,
                "contents": [{"$type": "text", "text": "second", "future": [null]}],
            },
        ],
    }));
    let mut state = read(&raw);
    work(&mut state, |messages| {
        let properties = &mut messages[1].additional_properties;
        properties.insert("mark".into(), json!(0));
    });
    // Only the changed message has a change, and it has only this one.
    raw["data"]["conversationHistory"][0]["messages"][1]["extensionData"] = json!({"mark": 0});
    assert_eq!(Value::Object(state.into_json()), raw);
}

#[test]
fn test_unknown_wrapper_is_opaque_without_recognized_python_profile() {
    let payloads = [
        json!(null),
        json!(false),
        json!(0),
        json!(""),
        json!([]),
        json!({}),
        json!({"type": "text", "text": "inert", "$runtimeType": "X"}),
        opaque(),
    ];
    for payload in payloads {
        let raw = saying(
            &json!({"role": "assistant", "contents": [{"$type": "unknown", "content": payload}]}),
        );
        let state = read(&raw);
        let message = first(&state);
        assert_eq!(message.contents[0].type_name(), "unknown");
        let properties = &message.contents[0].additional_properties;
        assert_eq!(properties.get("content"), Some(&payload));
        assert_eq!(Value::Object(state.into_json()), raw);
    }
}

#[test]
fn test_old_identity_sibling_is_not_interpreted() {
    for foreign in [
        json!(null),
        json!(false),
        json!(1),
        json!("old-public-id"),
        json!({}),
        json!([]),
    ] {
        let raw =
            saying(&json!({"role": "user", "messageId": "public", "originalMessageId": foreign}));
        let state = read(&raw);
        assert_eq!(names(&state), ["public"]);
        assert_eq!(first(&state).message_id.as_deref(), Some("public"));
        assert_eq!(Value::Object(state.into_json()), raw);
    }
}

fn profile(change: &Value) -> Value {
    let mut profile = json!({"profile": "agent-framework-python.history-identity", "version": 1});
    for (key, value) in change.as_object().into_iter().flatten() {
        profile[key] = value.clone();
    }
    profile
}

/// A message with an own name in the conversation. `None`: the field is missing.
fn named(id: Option<Value>, identity: Value) -> Value {
    let mut message = json!({"role": "user", "messageId": "public"});
    message["pythonHistoryIdentity"] = identity;
    if let Some(id) = id {
        message["pythonHistoryId"] = id;
    }
    message
}

#[test]
fn test_public_wire_id_and_profiled_internal_reconciliation_id() {
    let raw = saying(&named(
        Some(json!("private-occurrence")),
        profile(&json!({})),
    ));
    let state = read(&raw);
    assert_eq!(names(&state), ["private-occurrence"]);
    let stored = state.entries().next().unwrap();
    let stored = stored.stored_messages().next().unwrap();
    assert_eq!(stored.message_id(), Some("public"));
    assert_eq!(first(&state).message_id.as_deref(), Some("public"));
    assert_eq!(Value::Object(state.into_json()), raw);
}

#[test]
fn test_foreign_identity_profiles_are_not_validated_or_activated() {
    let foreign = [
        json!({}),
        json!({"pythonHistoryId": "inert"}),
        json!({"pythonHistoryId": null, "pythonHistoryIdentity": {"profile": "foreign", "version": 1}}),
        named(Some(json!("inert")), profile(&json!({"version": true}))),
        named(Some(json!("inert")), profile(&json!({"version": 2}))),
    ];
    for metadata in foreign {
        let mut message = map(metadata);
        message.insert("role".into(), "user".into());
        message.insert("messageId".into(), "public".into());
        let raw = saying(&message.into());
        let state = read(&raw);
        assert_eq!(names(&state), ["public"]);
        assert_eq!(Value::Object(state.into_json()), raw);
    }
}

#[test]
fn test_recognized_identity_profile_rejects_malformed_internal_id() {
    for id in [
        json!(null),
        json!(false),
        json!(0),
        json!(""),
        json!(" \t"),
        json!([]),
        json!({}),
    ] {
        let raw = saying(&named(Some(id), profile(&json!({}))));
        assert!(refused(&raw).contains("pythonHistoryId"));
    }
}

#[test]
fn test_recognized_identity_profile_requires_internal_id() {
    let raw = saying(&named(None, profile(&json!({}))));
    assert!(refused(&raw).contains("pythonHistoryId"));
}

#[test]
fn test_recognized_identity_profile_keeps_additive_unknown_fields_on_roundtrip() {
    let identity = profile(&json!({"future": {"opaque": [null, false, {}]}}));
    let raw = saying(&named(Some(json!("private-occurrence")), identity));
    let state = read(&raw);
    assert_eq!(names(&state), ["private-occurrence"]);
    check_quiet(&state);
    assert_eq!(Value::Object(state.into_json()), raw);
}

/// One content of each kind that the framework has.
fn core_contents() -> Vec<Value> {
    let call = json!({"type": "function_call", "call_id": "c", "name": "f"});
    vec![
        json!({"type": "text", "text": ""}),
        json!({"type": "text_reasoning"}),
        json!({"type": "data", "uri": "data:application/octet-stream;base64,AQID"}),
        json!({"type": "uri", "uri": "urn:test"}),
        json!({"type": "error"}),
        call.clone(),
        json!({"type": "function_result", "call_id": "c"}),
        json!({"type": "usage", "usage_details": {}}),
        json!({"type": "hosted_file", "file_id": "f"}),
        json!({"type": "hosted_vector_store", "vector_store_id": "v"}),
        json!({"type": "code_interpreter_tool_call"}),
        json!({"type": "code_interpreter_tool_result"}),
        json!({"type": "image_generation_tool_call"}),
        json!({"type": "image_generation_tool_result"}),
        json!({"type": "mcp_server_tool_call", "call_id": "c", "tool_name": "f"}),
        json!({"type": "mcp_server_tool_result", "call_id": "c"}),
        json!({"type": "search_tool_call", "call_id": "c", "tool_name": "f"}),
        json!({"type": "search_tool_result", "call_id": "c", "tool_name": "f"}),
        json!({"type": "shell_tool_call"}),
        json!({"type": "shell_tool_result"}),
        json!({"type": "shell_command_output"}),
        json!({"type": "computer_tool_call", "call_id": "c", "id": "i"}),
        json!({"type": "computer_tool_result", "call_id": "c"}),
        json!({"type": "function_approval_request", "id": "a", "function_call": call}),
        json!({"type": "function_approval_response", "id": "a", "approved": true, "function_call": call}),
        json!({"type": "oauth_consent_request", "consent_link": "https://example.com"}),
    ]
}

#[test]
fn test_new_core_content_is_canonical_typed_or_explicit_unknown() {
    for content in core_contents() {
        let message: Message =
            serde_json::from_value(json!({"role": "user", "contents": [content]})).unwrap();
        let (state, row) = saved(message.clone());
        let kinds: Vec<_> = contents()
            .iter()
            .map(|kind| kind["$type"].clone())
            .collect();
        assert!(kinds.contains(&row["contents"][0]["$type"]), "{row}");
        let cold = read(&Value::Object(state.into_json()));
        assert_eq!(first(&cold).contents, message.contents, "{content}");
    }
}

#[test]
fn test_low_level_legacy_unknown_entry_remains_opaque() {
    let mut raw = empty("1.1.0");
    raw["data"]["conversationHistory"] =
        json!([{"$type": "future-entry", "messages": "not interpreted", "future": null}]);
    let state = agent_framework_durable::SavedState::from_json(raw.clone()).unwrap();
    assert_eq!(state.json(), &map(raw));
}

#[test]
fn test_nullable_presence_and_current_value_mutation() {
    for (kind, field, required) in [
        ("error", "details", json!({})),
        ("functionResult", "result", json!({"callId": "c"})),
    ] {
        for is_present in [false, true] {
            let mut content: JsonMap = map(required.clone());
            content.insert("$type".into(), kind.into());
            if is_present {
                content.insert(field.into(), Value::Null);
            }
            let raw = saying(&json!({"role": "tool", "messageId": "one", "contents": [content]}));
            let state = read(&raw);
            check_quiet(&state);
            assert_eq!(Value::Object(state.into_json()), raw);
        }
    }
}

#[test]
fn test_duplicate_public_ids_keep_unique_reconciliation_across_reload() {
    let mut state = SessionState::new();
    let same = || message("user", "equal", "same");
    let two = AgentResponse {
        messages: vec![same(), same()],
        ..AgentResponse::default()
    };
    state.add_response("turn", &two, now()).unwrap();
    // Two messages with one public id: the first change gives the second one its own name.
    work(&mut state, |messages| {
        for message in messages {
            let properties = &mut message.additional_properties;
            properties.insert("mark".into(), json!(true));
        }
    });
    let own = names(&state);
    assert_ne!(own[0], own[1]);
    let public = rows(&state).into_iter().map(|row| row["messageId"].clone());
    assert_eq!(public.collect::<Vec<_>>(), ["same", "same"]);
    let cold = read(&Value::Object(state.clone().into_json()));
    assert_eq!(names(&cold), own);
    let ids = loaded(&cold).into_iter().map(|message| message.message_id);
    assert_eq!(
        ids.collect::<Vec<_>>(),
        own.into_iter().map(Some).collect::<Vec<_>>()
    );
    assert_eq!(cold, state);
}

#[test]
fn test_nullable_native_usage_and_provider_metadata_remain_detached() {
    for field in [
        "input_token_count",
        "output_token_count",
        "total_token_count",
    ] {
        let usage = json!({field: null, "provider": {"value": 1.5, "labels": [false, null]}});
        let content = json!({"type": "usage", "usage_details": usage});
        let message: Message =
            serde_json::from_value(json!({"role": "assistant", "contents": [content]})).unwrap();
        let (state, row) = saved(message.clone());
        let shared = &row["contents"][0]["usage"];
        // Nobody measured it, so there is no shared count.
        assert_eq!(shared.get("inputTokenCount"), None);
        assert_eq!(shared["extensionData"]["provider"], usage["provider"]);
        assert_eq!(first(&state).contents, message.contents);
    }
}

#[test]
fn test_typed_shared_usage_counts_override_metadata_only_in_projection() {
    for name in ["input", "output", "total"] {
        let usage = json!({
            format!("{name}TokenCount"): 7,
            "extensionData": {format!("{name}_token_count"): 99, "provider": null},
        });
        let raw =
            saying(&json!({"role": "assistant", "contents": [{"$type": "usage", "usage": usage}]}));
        let state = read(&raw);
        let message = first(&state);
        let ContentKind::Usage(content) = &message.contents[0].kind else {
            panic!("this is a content with token counts");
        };
        let counts = json!(content.usage_details);
        assert_eq!(counts[format!("{name}_token_count")], 7);
        assert_eq!(Value::Object(state.into_json()), raw);
    }
}

#[test]
fn test_response_projection_keeps_absent_and_precise_timestamp() {
    let precise = "2026-09-16T00:00:00.123456789Z";
    for at in [None, Some(precise)] {
        let mut entry = json!({"$type": "response"});
        if let Some(at) = at {
            entry["createdAt"] = at.into();
        }
        let state = read(&with(&entry));
        let response = state.entries().next().unwrap().response().unwrap();
        assert_eq!(response.created_at.as_deref(), at);
    }
    // The state keeps all digits of a new answer, too.
    let mut state = SessionState::new();
    let mut new = answer("text");
    new.created_at = Some(precise.to_owned());
    state.add_response("turn", &new, now()).unwrap();
    assert_eq!(state.entries().next().unwrap().created_at(), Some(precise));
}

//! An answer in the form that all languages share.

mod contents;
mod instances;
mod tokens;

use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_durable::state::StoredResponse;
use serde_json::{Value, json};

use crate::state::{map, opaque, small_values};

const PROFILE: &str = "agent-framework-python.core-fields";

fn with(content: &Value) -> Value {
    json!({"messages": [{"role": "assistant", "contents": [content]}]})
}

fn core_with(content: &Value) -> Value {
    json!({"type": "agent_response", "messages": [{"role": "assistant", "contents": [content]}]})
}

fn from_core(core: &Value) -> StoredResponse {
    StoredResponse::from_core(map(core.clone())).unwrap()
}

fn core_error(core: &Value) -> String {
    StoredResponse::from_core(map(core.clone()))
        .unwrap_err()
        .to_string()
}

fn load_error(payload: &Value) -> String {
    let stored = StoredResponse::from_json(map(payload.clone()));
    let error = stored
        .and_then(|stored| stored.response().map(drop))
        .unwrap_err();
    error.to_string()
}

/// Reads the saved JSON, checks that nothing in it changed, and gives the answer.
fn roundtrip(payload: &Value) -> AgentResponse {
    let stored = StoredResponse::from_json(map(payload.clone())).unwrap();
    let response = stored.response().unwrap();
    // What this version understands must have the same meaning after it went through the framework.
    let again = StoredResponse::new(&response, stored.value().cloned()).unwrap();
    // The text of an exception is private, so only its JSON form is the same.
    let json = |response: &AgentResponse| serde_json::to_value(response).unwrap();
    assert_eq!(json(&again.response().unwrap()), json(&response));
    assert_eq!(
        Value::from(stored.into_json()).to_string(),
        payload.to_string()
    );
    response
}

/// Checks that an answer of the framework gives the same JSON as its own JSON form does.
fn same_as_core(response: &AgentResponse) -> Value {
    let stored = StoredResponse::new(response, None).unwrap();
    assert_eq!(stored, from_core(&serde_json::to_value(response).unwrap()));
    let json = Value::from(stored.into_json());
    let again = serde_json::to_value(roundtrip(&json)).unwrap();
    assert_eq!(again, serde_json::to_value(response).unwrap());
    json
}

#[test]
fn test_canonical_interoperability_fixtures() {
    for text in [
        include_str!("../data/fixtures/shared-durable-agent-state-2.0-lossless.json"),
        include_str!("../data/fixtures/shared-durable-agent-state-2.0-pruned.json"),
        include_str!("../data/fixtures/shared-durable-agent-state-2.0.json"),
    ] {
        let state: Value = serde_json::from_str(text).unwrap();
        for result in state["data"]["terminalResults"]
            .as_object()
            .unwrap()
            .values()
        {
            roundtrip(&result["response"]);
        }
    }
}

#[test]
fn test_explicit_values_do_not_come_from_message_text() {
    for value in small_values() {
        let mut payload = with(&json!({"$type": "text", "text": "42"}));
        payload["value"] = value.clone();
        roundtrip(&payload);
        let mut core = core_with(&json!({"type": "text", "text": "42"}));
        core["value"] = value.clone();
        assert_eq!(from_core(&core).value(), Some(&value));
    }
}

#[test]
fn test_absent_value_does_not_trigger_lazy_text_parsing() {
    let response = AgentResponse::new(vec![Message::assistant("42")]);
    assert_eq!(StoredResponse::new(&response, None).unwrap().value(), None);
}

#[test]
fn test_core_typed_fields_extras_and_collisions_are_separate() {
    let mut source = core_with(&json!({
        "type": "function_call", "call_id": "c", "name": "tool", "arguments": "  { unfinished ",
        "annotations": [{"future": null}], "callId": "inert-collision",
        "additional_properties": {"coreContent": "provider", "arguments": "not-the-arguments"},
    }));
    source["response_id"] = json!("real");
    source["responseId"] = json!("extra");
    source["pythonCoreFields"] = json!({"provider": true});
    source["additional_properties"] =
        json!({"responseId": "metadata", "pythonCoreFields": "metadata"});
    source["messages"][0]["author_name"] = json!("writer");
    source["messages"][0]["authorName"] = json!("extra");
    let shared = Value::from(from_core(&source).into_json());
    assert_eq!(shared["responseId"], "real");
    assert_eq!(shared["extensionData"], source["additional_properties"]);
    let fields = &shared["pythonCoreFields"]["fields"];
    assert_eq!(fields["responseId"], "extra");
    assert_eq!(fields["pythonCoreFields"], json!({"provider": true}));
    let loaded = roundtrip(&shared);
    assert_eq!(loaded.messages[0].author_name.as_deref(), Some("writer"));
    let content = &loaded.messages[0].contents[0];
    let expected = &source["messages"][0]["contents"][0];
    assert_eq!(
        Value::from(content.additional_properties.clone()),
        expected["additional_properties"]
    );
    let core = serde_json::to_value(content).unwrap();
    for field in ["call_id", "arguments", "annotations"] {
        assert_eq!(core[field], expected[field]);
    }
}

#[test]
fn test_core_arbitrary_usage_metadata_is_not_coerced_or_dropped() {
    let usage = json!({"input_token_count": null, "output_token_count": 2, "provider": {"n": u64::MAX}, "fraction": 0.25});
    let shared = Value::from(
        from_core(&json!({"type": "agent_response", "messages": [], "usage_details": usage}))
            .into_json(),
    );
    let mut other = usage.clone();
    other.as_object_mut().unwrap().remove("output_token_count");
    assert_eq!(
        shared["usage"],
        json!({"outputTokenCount": 2, "extensionData": other})
    );
    let details = roundtrip(&shared).usage_details.unwrap();
    assert_eq!(serde_json::to_value(details).unwrap(), usage);
}

#[test]
fn test_native_usage_outside_int64_is_rejected_without_rewriting() {
    let bad = [
        json!(-1),
        json!(1_u64 << 63),
        json!(1e30),
        json!(true),
        json!(1.5),
        json!("1"),
        json!([]),
    ];
    for field in [
        "input_token_count",
        "output_token_count",
        "total_token_count",
    ] {
        for value in &bad {
            let usage = json!({field: value});
            core_error(&json!({"type": "agent_response", "messages": [], "usage_details": usage}));
            core_error(&core_with(
                &json!({"type": "usage", "usage_details": usage}),
            ));
        }
    }
}

#[test]
fn test_native_counter_writers_keep_exact_values_and_opaque_metadata() {
    let exact = (1_i64 << 53) + 1;
    for (value, expected) in [
        (json!(0), 0),
        (json!(0.0), 0),
        (json!(1.0), 1),
        (json!(exact), exact),
        (json!(i64::MAX), i64::MAX),
    ] {
        let provider = json!({"large": u64::MAX, "fraction": 0.25});
        let usage = json!({"input_token_count": value, "provider": provider});
        let stored =
            from_core(&json!({"type": "agent_response", "messages": [], "usage_details": usage}));
        assert_eq!(
            stored.json()["usage"].to_string(),
            json!({"inputTokenCount": expected, "extensionData": {"provider": provider}})
                .to_string()
        );
    }
}

#[test]
fn test_usage_int64_roundtrip_keeps_exact_values() {
    for field in ["inputTokenCount", "outputTokenCount", "totalTokenCount"] {
        for value in [
            json!(0),
            json!(1.0),
            json!((1_i64 << 53) + 1),
            json!(i64::MAX),
        ] {
            roundtrip(
                &json!({"messages": [], "usage": {field: value, "extensionData": {"opaque": u64::MAX}}}),
            );
        }
    }
}

#[test]
fn test_malformed_known_response_fields_are_rejected() {
    let long = "x".repeat(257);
    let patches = [
        json!({"messages": null}),
        json!({"messages": {}}),
        json!({"responseId": ""}),
        json!({"agentId": "\0"}),
        json!({"finishReason": long}),
        json!({"extensionData": {"": 1}}),
        json!({"extensionData": []}),
        json!({"createdAt": "2026-99-99T00:00:00Z"}),
        json!({"usage": {"inputTokenCount": null}}),
        json!({"usage": {"totalTokenCount": true}}),
        json!({"usage": {"outputTokenCount": 1.5}}),
        json!({"usage": {"extensionData": null}}),
        json!({"continuationToken": "!!!!"}),
        json!({"continuationToken": "AQID\n"}),
        json!({"continuationToken": "A".repeat(16_388)}),
    ];
    for patch in patches {
        let mut payload = json!({"messages": []});
        payload.as_object_mut().unwrap().extend(map(patch));
        load_error(&payload);
    }
}

fn target<'a>(payload: &'a mut Value, place: &str) -> &'a mut Value {
    match place {
        "response" => payload,
        "message" => &mut payload["messages"][0],
        _ => &mut payload["messages"][0]["contents"][0],
    }
}

#[test]
fn test_core_field_profile_cannot_override_known_response_or_content_fields() {
    let profile = |fields: Value| json!({"profile": PROFILE, "version": 1, "fields": fields});
    let payload =
        json!({"messages": [], "pythonCoreFields": profile(json!({"response_id": "spoof"}))});
    assert!(load_error(&payload).contains("cannot override"));
    let content = json!({"$type": "text", "text": "real", "pythonCoreFields": profile(json!({"text": "spoof"}))});
    assert!(load_error(&with(&content)).contains("cannot override"));
}

#[test]
fn test_foreign_core_profiles_remain_inert_and_roundtrip_at_their_original_level() {
    let profiles = [
        json!(null),
        json!(false),
        json!([]),
        json!("future encoding"),
        json!({}),
        json!({"version": 1, "fields": null}),
        json!({"profile": "foreign", "version": 1, "fields": {"role": "spoof", "text": "spoof"}}),
        json!({"profile": PROFILE, "version": 2, "fields": null}),
        json!({"profile": PROFILE, "version": true, "fields": null}),
        json!({"profile": PROFILE, "version": 1.0, "fields": null}),
    ];
    for place in ["response", "message", "content"] {
        for profile in &profiles {
            let mut payload = with(&json!({"$type": "text", "text": "real"}));
            target(&mut payload, place)["pythonCoreFields"] = profile.clone();
            let response = roundtrip(&payload);
            assert_eq!(
                (response.messages[0].role.as_str(), response.text().as_str()),
                ("assistant", "real")
            );
        }
    }
}

#[test]
fn test_recognized_malformed_core_profiles_fail_projection_not_wire_validation() {
    let fields = [
        json!(null),
        json!([]),
        json!(false),
        json!("x"),
        json!({"type": "spoof"}),
        json!({"raw_representation": {}}),
    ];
    for place in ["response", "message", "content"] {
        for fields in &fields {
            let mut payload = with(&json!({"$type": "text", "text": "real"}));
            target(&mut payload, place)["pythonCoreFields"] =
                json!({"profile": PROFILE, "version": 1, "fields": fields});
            StoredResponse::from_json(map(payload.clone()))
                .unwrap()
                .response()
                .unwrap_err();
        }
    }
}

#[test]
fn test_recognized_annotations_and_unprojected_message_time_keep_the_exact_shared_body() {
    let annotations =
        json!([{"type": "citation", "title": "", "start_index": 0, "future": [null, false]}]);
    let mut payload = with(&json!({
        "$type": "text", "text": "partial answer",
        "pythonCoreFields": {"profile": PROFILE, "version": 1, "fields": {"annotations": annotations, "future": null}},
        "future": {"type": "future", "value": -0.0},
    }));
    let message = &mut payload["messages"][0];
    message["createdAt"] = json!("2026-09-16T00:00:00.123456789+03:00");
    message["future"] = json!(false);
    message["extensionData"] = json!({"createdAt": "metadata only"});
    payload["extensionData"] = json!({"durable_outcome": "failed"});
    let response = roundtrip(&payload);
    assert_eq!(
        serde_json::to_value(&response.messages[0].contents[0]).unwrap()["annotations"],
        annotations
    );
    assert_eq!(response.additional_properties["durable_outcome"], "failed");
}

#[test]
fn test_shared_dictionary_is_not_mistaken_for_a_core_snapshot() {
    assert!(core_error(&json!({"messages": []})).contains("canonical Core"));
    let stored = from_core(&json!({"type": "agent_response", "messages": [], "value": null}));
    assert_eq!(stored.value(), Some(&Value::Null));
}

#[test]
fn test_all_shared_roles_preserve_absent_and_empty_message_fields() {
    for role in ["user", "assistant", "system", "tool", "developer"] {
        roundtrip(&json!({"messages": [{"role": role}]}));
        roundtrip(&json!({"messages": [{"role": role, "contents": [], "extensionData": {}}]}));
    }
}

#[test]
fn test_invalid_roles_are_rejected_on_both_boundaries() {
    for role in [json!(null), json!("future"), json!(1), json!({})] {
        load_error(&json!({"messages": [{"role": role}]}));
        core_error(&json!({"type": "agent_response", "messages": [{"role": role}]}));
    }
}

#[test]
fn test_default_instances_have_exactly_the_canonical_core_wire_body() {
    same_as_core(&AgentResponse::default());
    same_as_core(&AgentResponse::new(vec![Message::new(
        Role::ASSISTANT,
        vec![],
    )]));
    same_as_core(&AgentResponse::new(vec![Message::assistant("text")]));
}

#[test]
fn test_terminal_statuses_do_not_change_the_core_mapping_or_classify_partial_text() {
    for status in ["error", "already_completed", "accepted"] {
        let mut response = AgentResponse::new(vec![Message::assistant("partial answer")]);
        response.additional_properties =
            map(json!({"durable_status": status, "durable_outcome": "failed"}));
        let shared = same_as_core(&response);
        assert_eq!(
            shared["messages"][0]["contents"][0]["text"],
            "partial answer"
        );
        assert_eq!(
            shared["extensionData"],
            Value::from(response.additional_properties)
        );
    }
}

#[test]
fn test_core_response_metadata_keys_outside_shared_contract_are_explicitly_rejected() {
    for key in ["", " ", "bad\nkey", "\x7f", "\u{9f}", &"x".repeat(257)] {
        let source =
            json!({"type": "agent_response", "messages": [], "additional_properties": {key: 1}});
        assert!(core_error(&source).contains("extensionData key"));
    }
}

#[test]
fn test_valid_response_metadata_keys_and_unrestricted_business_keys_roundtrip() {
    let business = json!({"": 1, "\n": null, ("x".repeat(257)): false, "opaque": opaque()});
    let properties = json!({("x".repeat(256)): business});
    let source =
        json!({"type": "agent_response", "messages": [], "additional_properties": properties});
    let response = roundtrip(&from_core(&source).into_json().into());
    assert_eq!(Value::from(response.additional_properties), properties);
}

#[test]
fn test_public_validator_matches_shared_schema() {
    for (payload, is_valid) in [
        (json!({"messages": []}), true),
        (json!({"messages": [], "value": false}), true),
        (json!({"messages": null}), false),
        (json!({"messages": [], "extensionData": {"": 1}}), false),
    ] {
        assert_eq!(StoredResponse::from_json(map(payload)).is_ok(), is_valid);
    }
}

#[test]
fn test_approval_roundtrip_remains_actionable_for_hitl() {
    for approved in [false, true] {
        let call = json!({"type": "function_call", "call_id": "call", "name": "tool", "arguments": {"n": 0}});
        let call: Content = serde_json::from_value(call).unwrap();
        let request = Content::approval_request("approval", call);
        let pending = AgentResponse::new(vec![Message::new(Role::ASSISTANT, vec![request])]);
        let loaded = roundtrip(&same_as_core(&pending));
        assert_eq!(loaded.user_input_requests().count(), 1);
        let answer = loaded
            .user_input_requests()
            .next()
            .unwrap()
            .to_approval_response(approved)
            .unwrap();
        let answered = same_as_core(&AgentResponse::new(vec![Message::new(
            Role::USER,
            vec![answer],
        )]));
        let answered = roundtrip(&answered);
        assert_eq!(answered.user_input_requests().count(), 0);
        let content = serde_json::to_value(&answered.messages[0].contents[0]).unwrap();
        assert_eq!(content["type"], "function_approval_response");
        assert_eq!(
            (&content["id"], &content["approved"]),
            (&json!("approval"), &json!(approved))
        );
        assert_eq!(content["function_call"]["name"], "tool");
        assert_eq!(content["function_call"]["arguments"], json!({"n": 0}));
    }
}

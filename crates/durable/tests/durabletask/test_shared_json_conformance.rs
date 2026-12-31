//! The rules for the saved JSON that Python, .NET and this version share.

use agent_framework_core::types::ContentKind;
use agent_framework_durable::SavedState;
use serde_json::{Value, json};

use crate::state::{VERSIONS, empty, map, refused};

fn with(version: &str, message: &Value) -> Value {
    let mut raw = empty(version);
    raw["data"]["conversationHistory"] = json!([{
        "$type": "request", "createdAt": "2026-09-16T00:00:00Z", "correlationId": "synthetic-request",
        "messages": [message],
    }]);
    raw
}

fn says(content: &Value) -> Value {
    json!({"role": "assistant", "messageId": "synthetic-message", "contents": [content]})
}

fn read(raw: &Value) -> SavedState {
    let state = SavedState::from_json(raw.clone()).unwrap();
    assert_eq!(state.json(), &map(raw.clone()));
    state
}

/// The first message, for the framework.
fn first(state: &SavedState) -> agent_framework_core::types::Message {
    let messages = match state {
        SavedState::Current(state) => state.entries().next().unwrap().messages(),
        SavedState::Legacy(state) => state.entries().next().unwrap().messages(),
        other => panic!("{other:?} is a new kind"),
    };
    messages.unwrap().remove(0)
}

#[test]
fn test_content_metadata_survives_real_core_projection_and_cold_shared_state() {
    let text = include_str!("../data/tests/content-metadata-cases.json");
    let groups: Vec<Value> = serde_json::from_str(text).unwrap();
    let cases = groups
        .iter()
        .flat_map(|group| group["tests"].as_array().unwrap());
    for case in cases.filter(|case| case["valid"] == true) {
        let content = &case["data"];
        let raw = with(
            "2.0.0",
            &json!({
                "role": "assistant",
                "messageId": "synthetic-message",
                "extensionData": {"messageMetadata": [null, false]},
                "futureMessage": {"inert": u64::MAX},
                "contents": [content, {"$type": "text", "text": "second"}],
            }),
        );
        let state = read(&raw);
        let message = first(&state);
        assert_eq!(message.message_id.as_deref(), Some("synthetic-message"));
        assert_eq!(message.role.as_str(), "assistant");
        assert_eq!(message.contents.len(), 2);
        assert_eq!(message.contents[1].as_text(), Some("second"));
        let properties = Value::Object(message.contents[0].additional_properties.clone());
        let metadata = content.get("extensionData").filter(|data| data.is_object());
        let expected = if content["$type"] == "unknown" {
            // The content is of another program, so only its value is shown.
            json!({"content": content["content"]})
        } else {
            metadata.cloned().unwrap_or_else(|| json!({}))
        };
        assert_eq!(properties, expected, "{content}");
        let cold = SavedState::from_text(&Value::Object(state.json().clone()).to_string()).unwrap();
        assert_eq!(cold, state);
    }
}

#[test]
fn test_versioned_roles_remain_literal_not_mapped() {
    for version in VERSIONS {
        for role in ["developer", "", "producer-defined-role"] {
            let raw = with(
                version,
                &json!({"role": role, "messageId": "m", "contents": []}),
            );
            if version != "2.0.0" || role == "developer" {
                assert_eq!(first(&read(&raw)).role.as_str(), role);
            } else {
                assert!(refused(&raw).contains("role"));
            }
        }
    }
}

#[test]
fn test_versioned_arguments_preserve_wire_form_and_characterize_legacy_projection() {
    for version in VERSIONS {
        for arguments in [
            json!(""),
            json!(" { \"partial\": "),
            json!({"value": [null, false, i64::MAX]}),
        ] {
            let content = json!({
                "$type": "functionCall", "callId": "synthetic-call", "name": "f", "arguments": arguments,
            });
            let message = first(&read(&with(version, &says(&content))));
            let ContentKind::FunctionCall(call) = &message.contents[0].kind else {
                panic!("this is a call");
            };
            assert_eq!(call.call_id, "synthetic-call");
            assert_eq!(call.name, "f");
            assert_eq!(json!(call)["arguments"], arguments);
        }
    }
}

#[test]
fn test_uri_without_media_type_is_valid_without_inventing_wire_metadata() {
    for version in VERSIONS {
        let content = json!({"$type": "uri", "uri": "urn:synthetic"});
        let message = first(&read(&with(version, &says(&content))));
        let content = json!(message.contents[0]);
        assert_eq!(content["uri"], "urn:synthetic");
        assert_eq!(
            content.get("media_type").filter(|kind| !kind.is_null()),
            None
        );
    }
}

#[test]
fn test_legacy_alignment_does_not_admit_invalid_known_fields() {
    let call = |arguments: Value| {
        says(&json!({"$type": "functionCall", "callId": "c", "name": "f", "arguments": arguments}))
    };
    let messages = [
        json!({"contents": []}),
        json!({"role": null}),
        json!({"role": false}),
        json!({"role": 0}),
        json!({"role": []}),
        json!({"role": {}}),
        call(json!([])),
        call(json!(null)),
        says(&json!({"$type": "uri", "uri": false})),
        says(&json!({"$type": "uri", "uri": "urn:synthetic", "mediaType": null})),
    ];
    for version in VERSIONS {
        for message in &messages {
            refused(&with(version, message));
        }
    }
}

#[test]
fn test_noncontent_metadata_remains_object_only() {
    let places = [
        "",
        "/data",
        "/data/conversationHistory/0",
        "/data/conversationHistory/0/messages/0",
        "/data/conversationHistory/0/usage",
    ];
    for version in VERSIONS {
        for metadata in [json!(null), json!([]), json!(""), json!(0), json!(false)] {
            for place in places {
                let mut raw = with(version, &json!({"role": "assistant", "contents": []}));
                let entry = &mut raw["data"]["conversationHistory"][0];
                entry["$type"] = "response".into();
                entry["usage"] = json!({});
                read(&raw);
                raw.pointer_mut(place).unwrap()["extensionData"] = metadata.clone();
                refused(&raw);
            }
        }
    }
    let mut raw = crate::state::finished("succeeded", false, false);
    raw["data"]["terminalResults"]["c"]["response"]["extensionData"] = json!([]);
    refused(&raw);
}

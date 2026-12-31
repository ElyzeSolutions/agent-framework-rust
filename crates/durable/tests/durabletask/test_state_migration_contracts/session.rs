//! The saved session and all that the program does not know.

use serde_json::{Value, json};

use crate::migration::{OLD_VERSIONS, SESSION, apply, data, proven, refused, source};

#[test]
fn test_raw_unknown_nested_fields_order_session_and_source_are_preserved() {
    let mut source = source();
    source["futureRoot"] = json!({"nested": [null, {"keep": "雪"}]});
    let data = &mut source["data"];
    data["futureData"] = json!({"nested": [1]});
    data["session"] = json!({
        "session_id": SESSION,
        "service_session_id": "original-provider-thread",
        "state": {"external-store": {"provider-key": "original", "nested": [2]}},
        "futureSession": [3],
    });
    data["extensionData"] = json!({"keep": [4]});
    let history = &mut data["conversationHistory"];
    history[0]["futureEntry"] = json!({"nested": [5]});
    history[0]["messages"][0]["futureMessage"] = json!({"nested": [6]});
    history[0]["messages"][0]["contents"][0]["futureContent"] = json!({"nested": [7]});
    history[1]["usage"] = json!({"inputTokenCount": 0, "futureUsage": {"nested": [8]}});
    let request = json!({"$type": "request", "opaque": [null], "futureEntry": {"unknown": [9]}, "messages": []});
    history.as_array_mut().unwrap().push(request);
    let unknown =
        json!({"$type": "unknown", "content": {"$type": "futureContentKind", "payload": null}});
    let contents = &mut history[0]["messages"][0]["contents"];
    contents.as_array_mut().unwrap().push(unknown);

    let new = json!(apply(&source, &proven(&source)).unwrap().json());
    assert_eq!(new["futureRoot"], source["futureRoot"]);
    for field in [
        "futureData",
        "session",
        "extensionData",
        "conversationHistory",
    ] {
        assert_eq!(new["data"][field], source["data"][field], "{field}");
    }
    assert_eq!(new["schemaVersion"], "2.0.0");
}

#[test]
fn test_missing_logical_session_identity_is_filled_without_random_or_provider_state_reset() {
    for session in [
        None,
        Some(json!({})),
        Some(json!({"state": {"keep": [1]}})),
        Some(json!({"session_id": null, "state": {"keep": [1]}})),
        Some(json!({"session_id": "", "state": {"keep": [1]}})),
        Some(json!({"session_id": " ", "state": {"keep": [1]}})),
    ] {
        let mut source = source();
        let mut expected = session.clone().unwrap_or_else(|| json!({}));
        if let Some(session) = session {
            source["data"]["session"] = session;
        }
        expected["session_id"] = SESSION.into();
        if expected.get("state").is_none() {
            expected["state"] = json!({});
        }
        assert_eq!(data(&source, &proven(&source))["session"], expected);
    }
}

#[test]
fn test_conflicting_or_malformed_session_identity_fails() {
    for session in [
        json!({"session_id": "destination-id"}),
        json!({"session_id": true}),
        json!([]),
        json!(null),
    ] {
        let mut source = source();
        source["data"]["session"] = session;
        assert!(refused(&source, &proven(&source)).contains("session"));
    }
}

#[test]
fn test_migration_rejects_invalid_session_fields_without_mutating_inputs() {
    let state = [
        json!([]),
        json!(null),
        json!(7),
        json!(false),
        json!("opaque"),
    ];
    let service = [
        json!([]),
        json!(["id"]),
        json!(7),
        json!(1.5),
        json!(false),
        json!(true),
    ];
    let cases = state.map(|value| ("state", value)).into_iter();
    let cases = cases.chain(service.map(|value| ("service_session_id", value)));
    for (field, value) in cases {
        for version in OLD_VERSIONS {
            let mut source = source();
            source["schemaVersion"] = version.into();
            source["data"]["session"] =
                json!({field: value, "futureSession": {"keep": [false, null]}});
            let error = refused(&source, &proven(&source));
            let expected = format!("Legacy session.{field} must be");
            assert!(error.contains(&expected), "{error}");
        }
    }
}

#[test]
fn test_migration_preserves_session_json_without_core_deserialization() {
    let metadata = json!({"type": "message", "values": [null, false, 0, 1.5, {}, [], "雪"]});
    let services = [
        None,
        Some(json!(null)),
        Some(json!(" provider-id ")),
        Some(json!("")),
        Some(json!(" \t\n")),
        Some(json!({})),
        Some(json!({"conversation": "provider-id"})),
        Some(json!({"conversation_id": "c", "response_id": "r", "metadata": metadata})),
        Some(json!({"conversation_id": null, "response_id": 7, "future_id": false})),
    ];
    let typed =
        json!({"typed": {"type": "message", "opaque": [null, false, 0]}, "nested": [1, {}, null]});
    let states = [None, Some(json!({})), Some(typed)];
    for version in OLD_VERSIONS {
        for service in &services {
            for state in &states {
                let mut session = json!({
                    "session_id": SESSION,
                    "futureSession": {"pythonIngestion": {"messages": ["opaque"]}},
                });
                let mut add = |name: &str, value: &Option<Value>| {
                    if let Some(value) = value {
                        session[name] = value.clone();
                    }
                };
                add("service_session_id", service);
                add("state", state);
                let mut source = source();
                source["schemaVersion"] = version.into();
                source["data"]["session"] = session.clone();
                if state.is_none() {
                    session["state"] = json!({});
                }
                assert_eq!(data(&source, &proven(&source))["session"], session);
            }
        }
    }
}

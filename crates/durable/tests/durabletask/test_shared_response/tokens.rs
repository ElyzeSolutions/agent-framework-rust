//! Tokens for work that goes on at a provider.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{core_error, from_core, load_error, roundtrip};
use crate::state::map;

fn profile() -> Value {
    json!({"profile": "agent-framework-python.continuation", "version": 1, "format": "json"})
}

#[test]
fn test_python_json_continuation_has_an_identified_versioned_profile() {
    let token = json!({"provider": "test", "resume": {"$runtimeType": "inert", "offset": 0, "unicode": "é"}});
    let stored =
        from_core(&json!({"type": "agent_response", "messages": [], "continuation_token": token}));
    assert_eq!(stored.json()["pythonContinuationEncoding"], profile());
    let bytes = STANDARD
        .decode(stored.json()["continuationToken"].as_str().unwrap())
        .unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), token);
    assert_eq!(stored.foreign_token().unwrap(), None);
    let loaded = roundtrip(&stored.into_json().into());
    assert_eq!(Value::from(loaded.continuation_token.unwrap().0), token);
}

#[test]
fn test_foreign_tokens_are_preserved_but_never_parsed_or_treated_as_resumable() {
    let mut profiles = vec![
        None,
        Some(json!({})),
        Some(json!({"version": 1, "format": "json"})),
    ];
    for (key, value) in [
        ("version", json!(true)),
        ("version", json!(2)),
        ("format", json!("other")),
        ("profile", json!("foreign")),
    ] {
        let mut profile = profile();
        profile[key] = value;
        profiles.push(Some(profile));
    }
    for bytes in [b"\x00\xff\x01".as_slice(), br#"{"looks":"like-json"}"#, b""] {
        for profile in &profiles {
            let mut payload = json!({"messages": [], "continuationToken": STANDARD.encode(bytes)});
            if let Some(profile) = profile {
                payload["pythonContinuationEncoding"] = profile.clone();
            }
            assert_eq!(roundtrip(&payload).continuation_token, None);
            let stored = super::StoredResponse::from_json(map(payload)).unwrap();
            assert_eq!(stored.foreign_token().unwrap().as_deref(), Some(bytes));
        }
    }
}

#[test]
fn test_recognized_profile_rejects_invalid_json_dictionaries() {
    for token in [
        b"not JSON".as_slice(),
        b"\xff",
        b"null",
        b"[]",
        br#"{"n":NaN}"#,
        br#"{"a":1,"a":2}"#,
    ] {
        let payload = json!({
            "messages": [], "continuationToken": STANDARD.encode(token), "pythonContinuationEncoding": profile(),
        });
        assert!(load_error(&payload).contains("recognized Python continuation"));
    }
}

#[test]
fn test_non_dictionary_core_tokens_fail_instead_of_becoming_fake_resumable_tokens() {
    for token in [json!("text"), json!([1]), json!(null)] {
        core_error(&json!({"type": "agent_response", "messages": [], "continuation_token": token}));
    }
}

#[test]
fn test_instance_continuation_and_falsey_provider_usage_match_canonical_snapshot() {
    let source = json!({
        "type": "agent_response",
        "messages": [{"type": "message", "role": "assistant", "contents": [{"type": "text", "text": ""}]}],
        "continuation_token": {"fields": [], "pythonCoreFields": null, "offset": 0, "flag": false},
        "usage_details": {"input_token_count": 0, "output_token_count": null, "provider": {"n": false}},
    });
    let response = serde_json::from_value(source.clone()).unwrap();
    let shared = super::same_as_core(&response);
    assert_eq!(shared["pythonContinuationEncoding"], profile());
    assert_eq!(
        Value::from(response.continuation_token.unwrap().0),
        source["continuation_token"]
    );
}

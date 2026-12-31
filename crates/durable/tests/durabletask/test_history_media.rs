//! Pictures and times in saved messages.

use agent_framework_core::types::ContentKind;
use agent_framework_durable::SessionState;
use serde_json::{Value, json};

use crate::history::{answer, kinds, rows, summary, work};
use crate::retention::{now, old, push, text};

fn picture(kind: &str, uri: &str) -> SessionState {
    let content = json!({
        "$type": kind, "uri": uri, "mediaType": "image/png", "extensionData": {"trace": {"preserve": true}},
    });
    let mut state = SessionState::new();
    let message = json!({"role": "assistant", "messageId": "picture", "contents": [content]});
    push(&mut state, "response", Some("seed"), old(), &[message]);
    state
}

#[test]
fn test_cold_history_media_preserves_declared_kind_and_raw_fields() {
    let data = "data:image/png;base64,AQID";
    for (kind, uri) in [
        ("data", data),
        ("uri", data),
        ("uri", "https://example.test/a.png"),
    ] {
        let mut state = picture(kind, uri);
        let before = state.clone();
        work(&mut state, |messages| {
            let content = &messages[0].contents[0];
            let is_data = matches!(content.kind, ContentKind::Data(_));
            assert_eq!(is_data, kind == "data");
            let json = serde_json::to_value(content).unwrap();
            assert_eq!(
                (&json["uri"], &json["media_type"]),
                (&uri.into(), &"image/png".into())
            );
            assert_eq!(
                json["additional_properties"],
                json!({"trace": {"preserve": true}})
            );
        });
        assert_eq!(state, before);
    }
}

#[test]
fn test_canonical_profiled_data_content_cold_roundtrip_preserves_data_uri_and_core_fields() {
    let state = picture("data", "data:image/png;base64,AQID");
    let state = crate::retention::edit(&state, |raw| {
        let fields =
            json!({"annotations": [], "additional_properties": {"trace": {"preserve": "profile"}}});
        let profile = json!({"profile": "agent-framework-python.core-fields", "version": 1, "fields": fields});
        raw["data"]["conversationHistory"][0]["messages"][0]["contents"][0]["pythonCoreFields"] =
            profile;
    });
    let response = state.entries().next().unwrap().response().unwrap();
    let content = &response.messages[0].contents[0];
    assert!(matches!(content.kind, ContentKind::Data(_)));
    let own = Value::Object(content.additional_properties.clone());
    assert_eq!(own, json!({"trace": {"preserve": "profile"}}));
}

#[test]
fn test_new_naive_response_timestamp_uses_utc_and_can_be_written() {
    let mut answer = answer("answer");
    answer.created_at = Some("2026-09-18T01:02:03".to_owned());
    let mut state = SessionState::new();
    state.add_response("next", &answer, now()).unwrap();
    let state = SessionState::from_json(state.into_json()).unwrap();
    let entry = state.entries().next().unwrap();
    assert_eq!(entry.created_at(), Some("2026-09-18T01:02:03+00:00"));
}

#[test]
fn test_summary_follows_unchanged_loaded_occurrence() {
    let mut state = SessionState::new();
    push(
        &mut state,
        "request",
        Some("seed"),
        old(),
        &[text("first", "user", "first")],
    );
    work(&mut state, |messages| {
        messages.push(summary("summary", "summary", &["first"], false));
    });
    assert_eq!(kinds(&state), ["request", "compaction"]);
    let rows = rows(&state);
    assert_eq!(rows[0]["contents"][0]["text"], "first");
    assert_eq!(
        (&rows[1]["contents"][0]["text"], &rows[1]["messageId"]),
        (&"summary".into(), &"summary".into())
    );
}

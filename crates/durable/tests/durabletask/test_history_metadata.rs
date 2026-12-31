//! What the model gets from saved messages, and what an entry keeps of an answer.

use std::sync::Arc;

use agent_framework_agent::SessionHistory;
use agent_framework_compaction::CompactionProvider;
use agent_framework_core::History;
use agent_framework_core::types::Message;
use agent_framework_durable::SessionState;
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::history::{answer, loaded, turn, work};
use crate::host::Host;
use crate::retention::{edit, now, old, push, text};
use crate::service::{builder, durable};
use crate::watch::Watch;

fn with(contents: &Value) -> SessionState {
    let mut state = SessionState::new();
    let message = json!({"role": "assistant", "messageId": "one", "contents": contents});
    push(&mut state, "response", Some("seed"), old(), &[message]);
    state
}

#[test]
fn test_get_messages_filters_reasoning_spellings_without_mutating_storage() {
    let profile = json!({"profile": "agent-framework-python.core-fields", "version": 1, "fields": {"annotations": []}});
    let thought = json!({"$type": "reasoning", "text": "private", "pythonCoreFields": profile});
    let words = json!({"$type": "text", "text": "visible"});
    for (contents, texts) in [
        (json!([thought]), vec![]),
        (json!([thought, words]), vec!["visible"]),
    ] {
        let mut state = with(&contents);
        let before = state.clone();
        work(&mut state, |messages| {
            assert_eq!(crate::history::texts(messages), texts);
            assert!(messages.iter().all(|message| message.contents.len() == 1));
        });
        assert_eq!(state, before);
    }
}

#[test]
fn test_from_run_response_preserves_string_timestamp_with_nanoseconds_and_offset() {
    let mut answer = answer("done");
    answer.created_at = Some("2026-09-18T01:02:03.123456789+05:30".to_owned());
    let mut state = SessionState::new();
    state.add_response("corr", &answer, now()).unwrap();
    let entry = state.entries().next().unwrap();
    assert_eq!(entry.response().unwrap().created_at, answer.created_at);
}

#[test]
fn test_unrelated_response_metadata_edits_do_not_drop_raw_timestamp_precision_on_reload() {
    let at = "2026-09-18T01:02:03.123456789-04:30";
    let state = edit(
        &with(&json!([{"$type": "text", "text": "visible"}])),
        |raw| {
            raw["data"]["conversationHistory"][0]["createdAt"] = at.into();
        },
    );
    let mut state = state;
    work(&mut state, |messages| {
        messages[0]
            .additional_properties
            .insert("trace".to_owned(), 1.into());
    });
    assert_eq!(state.entries().next().unwrap().created_at(), Some(at));
}

#[test]
fn test_from_run_response_keeps_the_existing_default_now_policy_for_missing_or_invalid_timestamps()
{
    for at in [None, Some("not-a-timestamp")] {
        let mut answer = answer("done");
        answer.created_at = at.map(str::to_owned);
        let mut state = SessionState::new();
        state.add_response("corr", &answer, now()).unwrap();
        let entry = state.entries().next().unwrap();
        assert_eq!(
            entry
                .created_at()
                .unwrap()
                .parse::<chrono::DateTime<chrono::Utc>>()
                .unwrap(),
            now()
        );
    }
}

#[test]
fn test_known_content_extension_data_projects_to_core_additional_properties() {
    let profile = |name: &str| {
        let fields = json!({"additional_properties": {"trace": {"text": "profile"}}});
        json!({"profile": name, "version": 1, "fields": fields})
    };
    let own = json!({"trace": {"text": "extension"}});
    let cases = [
        (None, "extension"),
        (
            Some(profile("agent-framework-python.core-fields")),
            "profile",
        ),
        (Some(profile("foreign")), "extension"),
    ];
    for (profile, expected) in cases {
        let mut content = json!({"$type": "text", "text": "visible", "extensionData": own});
        if let Some(profile) = profile {
            content["pythonCoreFields"] = profile;
        }
        let mut state = with(&json!([content]));
        let before = state.clone();
        work(&mut state, |messages| {
            let properties = &messages[0].contents[0].additional_properties;
            assert_eq!(
                Value::Object(properties.clone()),
                json!({"trace": {"text": expected}})
            );
        });
        assert_eq!(state, before);
    }
}

#[test]
fn test_content_extension_data_remains_a_dictionary_even_when_business_keys_match_known_fields() {
    let own = json!({"text": "metadata", "callId": "metadata", "type": "metadata"});
    let state = with(&json!([{"$type": "text", "text": "visible", "extensionData": own}]));
    let messages = loaded(&state);
    assert_eq!(messages[0].text(), "visible");
    assert_eq!(
        Value::Object(messages[0].contents[0].additional_properties.clone()),
        own
    );
}

#[test]
fn test_unknown_content_wrappers_stay_opaque_controls() {
    let inner = json!({"$type": "text", "text": "not replayable", "type": "reasoning"});
    let state = with(
        &json!([{"$type": "unknown", "content": inner, "extensionData": {"trace": {"safe": true}}}]),
    );
    let messages = loaded(&state);
    assert_eq!(messages[0].text(), "");
    let content = serde_json::to_value(&messages[0].contents[0]).unwrap();
    assert_eq!(content["type"], "unknown");
    assert_eq!(content["additional_properties"]["content"], inner);
}

#[test]
fn test_error_responses_keep_other_metadata_but_force_durable_status_error() {
    let mut state = SessionState::new();
    push(
        &mut state,
        "errorResponse",
        Some("corr"),
        old(),
        &[text("one", "assistant", "done")],
    );
    let state = edit(&state, |raw| {
        let own = json!({"trace": {"tags": ["stored"]}, "durable_status": "accepted"});
        raw["data"]["conversationHistory"][0]["extensionData"] = own;
    });
    let response = state.entries().next().unwrap().response().unwrap();
    let expected = json!({"trace": {"tags": ["stored"]}, "durable_status": "error"});
    assert_eq!(Value::Object(response.additional_properties), expected);
}

#[test]
fn test_history_after_run_stores_response_entry_metadata() {
    let mut answer = answer("done");
    let own = json!({"trace": {"tags": ["stored"]}});
    answer.additional_properties = own.as_object().cloned().unwrap();
    let mut state = SessionState::new();
    turn(&mut state, vec![], &answer);
    assert_eq!(state.message_count(), 1);
    assert_eq!(state.entries().next().unwrap().json()["extensionData"], own);
}

#[test]
fn test_content_metadata_presence_and_profile_precedence() {
    for own in [None, Some(json!({})), Some(json!({"key": null}))] {
        let mut content = json!({"$type": "text", "text": "visible"});
        if let Some(own) = &own {
            content["extensionData"] = own.clone();
        }
        let mut state = with(&json!([content]));
        let before = state.clone();
        work(&mut state, |messages| {
            let found = Value::Object(messages[0].contents[0].additional_properties.clone());
            assert_eq!(found, own.clone().unwrap_or(json!({})));
        });
        assert_eq!(state, before);
    }
}

/// The state of a conversation with one old question.
fn seeded(question: &str) -> Value {
    let mut state = SessionState::new();
    push(
        &mut state,
        "request",
        Some("seed"),
        old(),
        &[text("seed", "user", question)],
    );
    Value::Object(state.into_json())
}

#[tokio::test]
async fn test_ensure_durable_history_loads_history_before_compaction_before_strategy_when_no_primary()
 {
    let watch = Watch {
        hides: Some("stored context"),
        ..Watch::default()
    };
    let client = FakeClient::new([say("answer")]);
    let agent = builder(&client)
        .provider(History::new(SessionHistory::new()))
        .provider(CompactionProvider::new().with_before(Arc::new(watch.clone())));
    let mut host = Host::new(durable(agent)).with_state(&seeded("stored context"));
    host.say("live input", "c0").await;
    // It sees the loaded messages, and not the new ones.
    assert_eq!(watch.seen(), [["stored context"]]);
    let requests = client.requests();
    let sent = requests[0].messages.visible().map(Message::text);
    assert_eq!(sent.collect::<Vec<_>>(), ["live input"]);
}

#[tokio::test]
async fn test_injected_compaction_order_has_explicit_forward_and_reverse_cadence() {
    for has_before in [false, true] {
        let (before, after) = (Watch::default(), Watch::default());
        let client = FakeClient::new([say("answer")]);
        let agent = if has_before {
            // Behind the history: the first to see it before a run, and too early to see the new messages after it.
            let compaction = after.after().with_before(Arc::new(before.clone()));
            let history = History::new(SessionHistory::new());
            builder(&client).provider(history).provider(compaction)
        } else {
            builder(&client).provider(after.after())
        };
        let mut host = Host::new(durable(agent)).with_state(&seeded("prior"));
        host.say("input", "c0").await;
        if has_before {
            assert_eq!(before.seen(), [["prior"]]);
            assert_eq!(after.seen(), [["prior"]]);
        } else {
            assert_eq!(after.seen(), [["prior", "input", "answer"]]);
        }
        let talk: Vec<_> = host.talk().into_iter().map(|(_, text)| text).collect();
        assert_eq!(talk, ["prior", "input", "answer"]);
    }
}

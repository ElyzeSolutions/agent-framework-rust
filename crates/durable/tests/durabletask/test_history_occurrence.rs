//! A new message with the id of an old one is another message. And the place of the conversation in the session.

use agent_framework_agent::SessionHistory;
use agent_framework_core::{History, keys};
use agent_framework_durable::{HistoryMode, SessionState};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::history::{loaded_texts, message, names, rows, work};
use crate::host::Host;
use crate::retention::{old, push, request, text};
use crate::service::{builder, durable, saved_session};
use crate::state::{empty, read};
use crate::watch::Watch;

const OWN: &str = "custom-history";

#[test]
fn test_new_colliding_message_is_distinct_from_loaded_occurrence() {
    for is_removed in [false, true] {
        let mut state = SessionState::new();
        push(
            &mut state,
            "request",
            Some("seed"),
            old(),
            &[text("same", "user", "original")],
        );
        work(&mut state, |messages| {
            if is_removed {
                messages.clear();
            }
            messages.push(message("assistant", "inserted", "same"));
        });
        assert_eq!(loaded_texts(&state), ["original", "inserted"]);
        let own = names(&state);
        assert!(own[0] == "same" && own[1] != "same");
        let rows = rows(&state);
        assert_eq!(rows[1]["messageId"], "same");
        let is_hidden = rows[0]["extensionData"]["_excluded"] == true;
        assert_eq!(is_hidden, is_removed);
    }
}

#[tokio::test]
async fn test_no_primary_uses_the_configured_compaction_source() {
    let watch = Watch::default();
    let client = FakeClient::new([say("answer-1")]);
    let agent = builder(&client)
        .provider(watch.after().with_history_id(OWN))
        .provider(History::new(SessionHistory::with_id(OWN)));
    let mut seed = SessionState::new();
    let prior = text("prior", "user", "prior");
    push(&mut seed, "request", Some("seed"), old(), &[prior]);
    let agent = durable(agent).with_history(HistoryMode::Session(OWN.to_owned()));
    let mut host = Host::new(agent).with_state(&Value::Object(seed.into_json()));
    host.say("input", "c0").await;
    assert_eq!(watch.seen(), [["prior", "input", "answer-1"]]);
    assert_eq!(host.talk().len(), 3);
}

/// A copy for an audit has the usual key, and the conversation has its own one.
#[tokio::test]
async fn test_custom_history_source_does_not_conflict_with_default_named_audit_sink() {
    let client = FakeClient::new(["one", "two"].map(say));
    let agent = builder(&client)
        .provider(History::new(SessionHistory::with_id(OWN)))
        .provider(History::new(SessionHistory::new()).write_only());
    let agent = durable(agent).with_history(HistoryMode::Session(OWN.to_owned()));
    let mut host = Host::new(agent);
    host.say("a", "c0").await;
    host.say("b", "c1").await;
    assert_eq!(host.talk().len(), 4);
    assert_eq!(client.requests()[1].messages.visible().count(), 3);
    let session = saved_session(&host);
    let copy = session["state"][keys::HISTORY]["messages"].as_array();
    assert_eq!(copy.unwrap().len(), 4);
    assert!(session["state"].get(OWN).is_none());
}

#[test]
fn test_explicit_empty_ingestion_positions_are_not_an_omission() {
    for positions in [None, Some(json!({})), Some(json!({"producer": 4}))] {
        let mut raw = empty("2.0.0");
        if let Some(positions) = &positions {
            raw["data"]["ingestedPositions"] = positions.clone();
        }
        let mut state = read(&raw);
        request(&mut state, "c0");
        assert_eq!(
            state.json()["data"].get("ingestedPositions"),
            positions.as_ref()
        );
    }
}

//! What of the session is in the state, and what is not.

use agent_framework_agent::SessionHistory;
use agent_framework_core::History;
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::host::{Host, chat};
use crate::service::{Probe, builder, durable, saved_session, with_values};

#[tokio::test]
async fn test_get_missing_snapshot_does_not_mutate() {
    for session in [
        None,
        Some(json!({})),
        Some(json!({"state": {"values": [0]}})),
    ] {
        let probe = Probe::default();
        let client = FakeClient::new([say("one")]);
        let mut state = crate::state::empty("2.0.0");
        if let Some(session) = session {
            state["data"]["session"] = session;
        }
        let agent = durable(builder(&client).provider(probe.clone()));
        let mut host = Host::of(agent, "thread").with_state(&state);
        host.say("hello", "turn").await;
        let session = probe.session();
        assert_eq!(session.id(), host.entity.to_string());
        assert_eq!(session.get::<Value>("values").unwrap(), None);
    }
}

#[tokio::test]
async fn test_get_set_isolate_structured_service_id_and_nested_state() {
    let client = FakeClient::new(["one", "two"].map(say));
    let probe = Probe::default();
    let agent = || durable(builder(&client).provider(probe.clone()));
    let values = json!({"application": {"values": [false, 0, null]}});
    let mut host = with_values(agent(), values);
    let before = saved_session(&host);
    for turn in ["first", "second"] {
        host.agent = agent();
        host.say("hello", turn).await;
        assert_eq!(saved_session(&host), before);
        // Somebody holds the session of the last turn and changes it.
        let old = probe.session();
        old.set("application", json!("changed"));
        old.set_service_id(Some(json!("changed")));
    }
}

/// The name of a type in saved data is only text.
#[tokio::test]
async fn test_get_registers_loaded_decoder_without_importing_payload_type() {
    let values = json!({
        "nested": [{"type": "entity_store_loaded_state", "values": [{"count": 1}]}],
        "unknown": {"type": "uninstalled_entity_store_plugin.State", "values": [0]},
    });
    let client = FakeClient::new([say("one")]);
    let mut host = with_values(chat(&client), values.clone());
    host.say("hello", "turn").await;
    assert_eq!(saved_session(&host)["state"], values);
}

#[tokio::test]
async fn test_set_filters_only_selected_top_level_transients() {
    let values = json!({
        "in_memory": {"custom": {"messages": [false, 0]}},
        "external": {"messages": [false, 0]},
        "messages": ["application"],
    });
    let client = FakeClient::new([say("one")]);
    let mut host = with_values(chat(&client), values.clone());
    host.say("hello", "turn").await;
    // The conversation is in the entries of the state and nowhere else.
    assert_eq!(saved_session(&host)["state"], values);
    let talk = [("user", "hello"), ("assistant", "one")];
    assert_eq!(
        host.talk(),
        talk.map(|(role, text)| (role.to_owned(), text.to_owned()))
    );
}

/// A second memory of the program is its own thing, also when it is in the session.
#[tokio::test]
async fn test_set_without_matching_source_preserves_history() {
    let client = FakeClient::new(["one", "two"].map(say));
    let agent = || {
        let own = SessionHistory::with_id("own");
        durable(
            builder(&client)
                .provider(History::new(SessionHistory::new()))
                .provider(History::new(own).write_only()),
        )
    };
    let mut host = Host::of(agent(), "thread");
    host.say("hello", "first").await;
    host.agent = agent();
    host.say("again", "second").await;
    let state = saved_session(&host)["state"].clone();
    assert_eq!(state["own"]["messages"].as_array().unwrap().len(), 4);
    assert_eq!(state.get("in_memory"), None);
}

#[tokio::test]
async fn test_set_omits_transient_only_bag_and_restores_reference() {
    let client = FakeClient::new([say("one")]);
    let probe = Probe::default();
    let mut host = Host::of(durable(builder(&client).provider(probe.clone())), "thread");
    host.say("hello", "turn").await;
    assert_eq!(saved_session(&host)["state"], json!({}));
    // The session of the turn still has the conversation.
    let live: Value = probe.session().get("in_memory").unwrap().unwrap();
    assert_eq!(live["messages"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn test_delete_only_session_preserves_history_results_receipts_and_unknowns() {
    let mut state = crate::state::finished("succeeded", true, false);
    state["data"]["session"] = json!({"session_id": "logical-id", "state": {}});
    state["data"]["extensionData"] = json!({"owner": {"value": 1}});
    state["data"]["future"] = json!([0]);
    let client = FakeClient::new([say("one")]);
    let agent =
        chat(&client).with_clock(std::sync::Arc::new(crate::state::At(crate::state::noon())));
    let mut host = Host::of(agent, "thread").with_state(&state);
    let mut wanted = host.raw();
    wanted["data"].as_object_mut().unwrap().remove("session");
    wanted["data"]["conversationHistory"] = json!([]);
    for _ in 0..2 {
        host.reset().await;
        assert_eq!(host.raw(), wanted);
    }
}

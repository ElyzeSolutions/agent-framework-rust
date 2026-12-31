//! Port of `test_migration_input_provenance.py`: how far a sender was read is one thing, the public id of a message is another one.

use agent_framework_core::types::Message;
use agent_framework_durable::state::message_identity;
use agent_framework_durable::{DurableRunRequest, SessionState};
use serde_json::{Value, json};

use crate::migration::{OLD_VERSIONS, apply, inputs, known, place, refused, with_turns};
use crate::state::{empty, map};

const IDS: [&str; 7] = [
    "custom",
    "wf_source_0",
    "wf_source_9",
    "wf_source_-1",
    "wf_source_true",
    "wf__3",
    "wf_source_3\n",
];

fn asked(id: &str, version: &str) -> Value {
    let mut source = empty(version);
    source["data"]["conversationHistory"] = json!([
        {"$type": "request", "messages": [{"role": "user", "messageId": id, "contents": []}]},
    ]);
    source
}

/// A state without a conversation that read the senders up to these positions.
fn counted(positions: &Value, version: &str) -> Value {
    let mut source = empty(version);
    source["data"]["ingestedPositions"] = positions.clone();
    source
}

fn user(text: &str, id: &str) -> Message {
    let mut message = Message::user(text);
    message.message_id = Some(id.into());
    message
}

fn name(message: &Message) -> String {
    message_identity(message).unwrap()
}

/// The new state after a restart.
fn migrate(source: &Value, list: Option<Value>) -> SessionState {
    let mut order = with_turns(source, &[]);
    if let Some(list) = list {
        order = order.with_inputs(list);
    }
    apply(source, &order).unwrap()
}

fn refuse(source: &Value, list: Value) -> String {
    refused(source, &with_turns(source, &[]).with_inputs(list))
}

/// The messages that the agent did not take before.
fn new_messages(state: &SessionState, messages: &[&Message]) -> Vec<Message> {
    let request = json!({
        "message": "", "correlationId": "next", "contextMessages": messages,
    });
    let request = DurableRunRequest::from_json(request).unwrap();
    state.new_messages(&request).unwrap().messages().unwrap()
}

fn data(state: &SessionState) -> Value {
    json!(state.json())["data"].clone()
}

#[test]
fn test_retained_id_only_compatibility_is_independent_of_public_spelling() {
    for version in OLD_VERSIONS {
        for id in IDS {
            let source = asked(id, version);
            let state = migrate(&source, None);
            assert_eq!(known(&data(&state)), json!({id: null}));
            assert_eq!(new_messages(&state, &[&user("later body", id)]).len(), 0);
            assert_eq!(
                data(&state)["conversationHistory"],
                source["data"]["conversationHistory"]
            );
        }
    }
}

#[test]
fn test_unpositioned_journal_preserves_exact_revisions_for_every_public_spelling() {
    for version in OLD_VERSIONS {
        for id in IDS {
            for places in [None, Some(json!([null, null]))] {
                let source = asked(id, version);
                let [first, revised] = [user("accepted", id), user("accepted revision", id)];
                let list = inputs(&source, &[first.clone(), revised.clone()], places);
                let state = migrate(&source, Some(list));
                let names = json!({id: [name(&first), name(&revised)]});
                assert_eq!(known(&data(&state)), names);
                let next = user("not yet accepted", id);
                let new = new_messages(&state, &[&first, &revised, &next]);
                assert_eq!(new, [next]);
            }
        }
    }
}

#[test]
fn test_complete_journal_cannot_hide_retained_ids_behind_workflow_spelling() {
    for version in OLD_VERSIONS {
        for id in IDS {
            let source = asked(id, version);
            let error = refuse(&source, inputs(&source, &[], None));
            let text = "every retained legacy request message ID";
            assert!(error.contains(text), "{error}");
        }
    }
}

#[test]
fn test_sparse_maxima_use_only_explicit_acceptance_attribution() {
    for version in OLD_VERSIONS {
        for id in ["wf_source_3", "opaque-positioned-input", "wf_different_99"] {
            let mut source = asked("wf_source_9", version);
            source["data"]["ingestedPositions"] = json!({"source": 3, "other": 0});
            let messages = [
                user("accepted 3", id),
                user("custom, not position 9", "wf_source_9"),
                user("accepted 1", "wf_source_1"),
                user("accepted 0", "another opaque id"),
                user("accepted 3 revised", id),
            ];
            let places = json!([
                place("source", 3),
                null,
                place("source", 1),
                place("other", 0),
                place("source", 3),
            ]);
            let state = migrate(&source, Some(inputs(&source, &messages, Some(places))));
            assert_eq!(
                data(&state)["ingestedPositions"],
                source["data"]["ingestedPositions"]
            );
            let names = json!({
                id: [name(&messages[0]), name(&messages[4])],
                "wf_source_9": [name(&messages[1])],
                "wf_source_1": [name(&messages[2])],
                "another opaque id": [name(&messages[3])],
            });
            assert_eq!(known(&data(&state)), names);

            let gap = user("unseen gap", "wf_source_2");
            let mut sent: Vec<&Message> = messages.iter().collect();
            sent.push(&gap);
            assert_eq!(new_messages(&state, &sent), std::slice::from_ref(&gap));
            // A compaction that removes the whole conversation does not touch these notes.
            let mut raw = json!(state.json());
            raw["data"]["conversationHistory"] = json!([]);
            let pruned = SessionState::from_json(map(raw)).unwrap();
            assert_eq!(new_messages(&pruned, &sent), [gap]);
        }
    }
}

#[test]
fn test_matching_id_and_producer_are_not_proof_of_cursor_attribution() {
    for version in OLD_VERSIONS {
        let source = counted(&json!({"source": 3}), version);
        let list = inputs(&source, &[user("accepted", "wf_source_3")], None);
        let error = refuse(&source, list);
        assert!(error.contains("messagePositions"), "{error}");
    }
}

#[test]
fn test_integral_json_positions_are_preserved_while_comparing_normalized_maxima() {
    for version in OLD_VERSIONS {
        for (old, position) in [
            (0.0, 0_u64),
            (3.0, 3),
            (9_007_199_254_740_992.0, 9_007_199_254_740_992),
        ] {
            let source = counted(&json!({"producer": old}), version);
            let places = json!([{"producer": "producer", "position": position}]);
            let list = inputs(&source, &[user("accepted", "opaque")], Some(places));
            let state = migrate(&source, Some(list));
            let new = &data(&state)["ingestedPositions"]["producer"];
            assert!(new.is_f64(), "{new}");
            assert_eq!(*new, old);
        }
    }
}

#[test]
fn test_malformed_attribution_is_rejected_without_mutation() {
    let source = counted(&json!({"source": 3}), "1.1.0");
    for places in [
        json!(null),
        json!(false),
        json!({}),
        json!([]),
        json!([null, null]),
        json!([false]),
        json!(["source:3"]),
        json!([{}]),
        json!([{"producer": "source"}]),
        json!([{"position": 3}]),
        json!([{"producer": "source", "position": 3, "extra": true}]),
        json!([{"producer": " ", "position": 3}]),
        json!([{"producer": 1, "position": 3}]),
        json!([{"producer": "source", "position": true}]),
        json!([{"producer": "source", "position": -1}]),
        json!([{"producer": "source", "position": 3.0}]),
        json!([{"producer": "source", "position": "3"}]),
    ] {
        let list = inputs(
            &source,
            &[user("accepted", "wf_source_3")],
            Some(places.clone()),
        );
        let error = refuse(&source, list);
        assert!(error.contains("messagePositions"), "{places}: {error}");
    }
}

#[test]
fn test_cursor_consistency_uses_attribution_not_an_id_that_appears_to_match() {
    let source = counted(&json!({"source": 3}), "1.1.0");
    for places in [
        json!([null]),
        json!([place("other", 3)]),
        json!([place("source", 2)]),
    ] {
        let list = inputs(&source, &[user("accepted", "wf_source_3")], Some(places));
        let error = refuse(&source, list);
        assert!(error.contains("producers and maximum positions"), "{error}");
    }
}

#[test]
fn test_nonempty_attribution_cannot_invent_an_absent_scalar_cursor() {
    let source = empty("1.1.0");
    let places = json!([place("source", 0)]);
    let list = inputs(&source, &[user("accepted", "opaque")], Some(places));
    let error = refuse(&source, list);
    assert!(error.contains("producers and maximum positions"), "{error}");
}

#[test]
fn test_reconciliation_identity_is_not_the_public_migration_receipt_key() {
    let mut source = asked("wf_source_0", "1.1.0");
    let message = &mut source["data"]["conversationHistory"][0]["messages"][0];
    message["pythonHistoryId"] = "internal-reconciliation".into();
    message["pythonHistoryIdentity"] =
        json!({"profile": "agent-framework-python.history-identity", "version": 1});
    let public = user("accepted", "wf_source_0");
    for has_list in [false, true] {
        let list = has_list.then(|| inputs(&source, std::slice::from_ref(&public), None));
        let state = migrate(&source, list);
        let names = if has_list {
            json!([name(&public)])
        } else {
            json!(null)
        };
        assert_eq!(known(&data(&state)), json!({"wf_source_0": names}));
        assert_eq!(
            data(&state)["conversationHistory"],
            source["data"]["conversationHistory"]
        );
    }
}

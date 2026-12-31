//! A conversation of an older program goes on in the function of its own address.

use std::sync::Arc;

use agent_framework_azurefunctions::Configure;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::state::snapshot_digest;
use agent_framework_durable::{AddressVersion, DurableAgent, OldProof, Retention, StateBudget};
use agent_framework_testkit::{FakeClient, Reply, say};
use serde_json::{Value, json};

use crate::model::Talk;

const OLD_ADDRESS: &str = "@dafx-assistant@original-key";
const NEW_ADDRESS: &str = "@dafx-v2-assistant@original-key";
const TIME: &str = "2024-01-01T00:00:00+00:00";

fn model() -> FakeClient {
    FakeClient::new(["reply-1", "reply-2"].map(say))
}

fn talk(client: &FakeClient, address: &str, configure: Configure) -> Talk {
    Talk::new(
        client.clone(),
        "assistant",
        address,
        AddressVersion::V2,
        configure,
    )
}

/// An app that goes on with the conversations of the older program.
fn open(client: &FakeClient, address: &str, state: Option<&Value>) -> Talk {
    let configure = Arc::new(DurableAgent::with_old_sessions);
    talk(client, address, configure).with_state(state)
}

fn mark() -> Value {
    json!({"contract": "dafx.agent-state", "version": "2.0.0"})
}

fn old_state(version: &str, history: &Value) -> Value {
    json!({"schemaVersion": version, "data": {"conversationHistory": history}})
}

fn new_state() -> Value {
    json!({"schemaVersion": "2.0.0", "data": {
        "conversationHistory": [], "terminalResults": {}, "completionReceipts": {},
    }})
}

fn old_turn() -> Value {
    let entry = |kind: &str, role: &str, text: &str| {
        json!({
            "$type": kind, "correlationId": "old-turn", "createdAt": TIME,
            "messages": [{
                "role": role, "messageId": format!("{kind}-id"),
                "contents": [{"$type": "text", "text": text}],
            }],
        })
    };
    json!([
        entry("request", "user", "old request"),
        entry("response", "assistant", "old reply"),
    ])
}

#[tokio::test]
async fn test_functions_handler_upgrades_original_entity_and_cold_retry_is_noop() {
    for version in ["1.0.0", "1.1.0", "1.2.0"] {
        let client = model();
        let mut old = open(&client, OLD_ADDRESS, Some(&old_state(version, &json!([]))));
        let answer = old.run("hello", "turn-1").await.unwrap();

        let upgraded = old.state();
        assert_eq!(upgraded["schemaVersion"], "2.0.0");
        assert_eq!(upgraded["dafxSchema"], mark());
        assert_eq!(upgraded["data"]["session"]["session_id"], OLD_ADDRESS);
        assert_eq!(upgraded["data"].get("migration"), None);
        assert_eq!(client.calls(), 1);

        let cold = model();
        let mut restarted = open(&cold, OLD_ADDRESS, Some(&upgraded));
        assert_eq!(restarted.run("hello", "turn-1").await.unwrap(), answer);
        assert_eq!(restarted.state(), upgraded);
        assert_eq!(cold.calls(), 0);
    }
}

#[tokio::test]
async fn test_functions_supplied_malformed_evidence_rejects_before_model_and_preserves_state() {
    for wrong in [json!([]), Value::Null] {
        for is_turns in [false, true] {
            for history in [json!([]), old_turn()] {
                let wrong = wrong.clone();
                let configure: Configure = Arc::new(move |agent: DurableAgent| {
                    let wrong = wrong.clone();
                    agent.with_old_proofs(move |_, _| {
                        let (inputs, turns) = if is_turns {
                            (None, Some(wrong.clone()))
                        } else {
                            (Some(wrong.clone()), None)
                        };
                        Ok(OldProof { inputs, turns })
                    })
                });
                let state = old_state("1.1.0", &history);
                let mut old = talk(&model(), OLD_ADDRESS, configure).with_state(Some(&state));

                // The request is wrong, too, but the state comes first.
                let error = old.refused("run", Some(&json!("no request"))).await;
                assert!(error.contains("evidence"), "{error}");
            }
        }
    }
}

#[tokio::test]
async fn test_functions_reset_budget_includes_the_committed_schema_marker() {
    let mut expected = new_state();
    expected["dafxSchema"] = mark();
    let size = expected.to_string().len() as u64;
    for (bytes, is_enough) in [(size - 1, false), (size, true), (size + 1, true)] {
        let configure: Configure = Arc::new(move |agent: DurableAgent| {
            let rules = Retention::new().with_budget(StateBudget::Bytes(bytes));
            agent.with_old_sessions().with_retention(rules)
        });
        let client = model();
        let mut new = talk(&client, NEW_ADDRESS, configure).with_state(Some(&new_state()));
        if is_enough {
            new.call("reset", None).await.unwrap();
            assert_eq!(new.state(), expected);
        } else {
            new.refused("reset", None).await;
        }
        assert_eq!(client.calls(), 0);
    }
}

#[tokio::test]
async fn test_functions_export_import_accepts_reset_destination_and_preserves_cold_retry_identity()
{
    let client = model();
    let mut new = open(&client, NEW_ADDRESS, None);
    new.call("reset", None).await.unwrap();
    assert_eq!(new.state()["dafxSchema"], mark());
    let source = old_state("1.1.0", &json!([]));
    let mut order = json!({
        "sourceDigest": snapshot_digest(source.as_object().unwrap()),
        "source": source,
        "sourceSessionId": "legacy-source",
        "destinationSessionId": NEW_ADDRESS,
        "migrationId": "migration-1",
        "ownershipTransferId": "transfer-1",
    });

    let result = new.call("migrate", Some(&order)).await.unwrap();

    let committed = new.state();
    let binding = &committed["data"]["migration"];
    assert_eq!(binding["destinationSessionId"], NEW_ADDRESS);
    let mut restarted = open(&client, NEW_ADDRESS, Some(&committed));
    let again = restarted.call("migrate", Some(&order)).await.unwrap();
    assert_eq!((again, restarted.state()), (result, committed));
    order["migrationId"] = "different-migration".into();
    restarted.refused("migrate", Some(&order)).await;
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_functions_populated_cutover_protects_new_attempts_and_keeps_old_history() {
    for version in ["1.0.0", "1.1.0", "1.2.0"] {
        for id in ["old-turn", "new-turn"] {
            for is_failed in [false, true] {
                let client = if is_failed {
                    let error = Error::new(ErrorKind::ChatClient, "new invocation failed");
                    FakeClient::new([Reply::Broken(Vec::new(), error)])
                } else {
                    model()
                };
                let mut old = open(&client, OLD_ADDRESS, Some(&old_state(version, &old_turn())));
                let answer = old.run("hello", id).await.unwrap();
                assert_eq!(client.calls(), 1);

                let state = old.state();
                let history = state["data"]["conversationHistory"].as_array().unwrap();
                assert_eq!(json!(history[..2]), old_turn());
                let receipts = state["data"]["completionReceipts"].as_object().unwrap();
                assert_eq!(receipts.len(), 1);
                let outcome = if is_failed { "failed" } else { "succeeded" };
                assert_eq!(receipts[id]["outcome"], outcome);

                let cold = model();
                let mut restarted = open(&cold, OLD_ADDRESS, Some(&state));
                assert_eq!(restarted.run("hello", id).await.unwrap(), answer);
                assert_eq!((restarted.state(), cold.calls()), (state, 0));
                if id == "new-turn" {
                    // Nobody proved the old turn, so it runs again.
                    restarted.run("retry old", "old-turn").await.unwrap();
                    assert_eq!(cold.calls(), 1);
                }
            }
        }
    }
}

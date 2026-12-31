//! Port of `test_entity_schema_upgrade.py`: a conversation of the old program goes on at its own address.

mod addresses;
mod workflows;

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::names::AddressVersion;
use agent_framework_durable::state::{Migration, OldTurns};
use agent_framework_durable::{
    DurableAgent, OldProof, Retention, SavedState, StateBudget, StateCapacityError,
};
use agent_framework_testkit::{FakeClient, ManualClock, Reply, say};
use serde_json::{Value, json};

use crate::host::{Host, Plain, chat};
use crate::migration::{OLD_VERSIONS, apply, digest, entry, result, turns, with_history};
use crate::moved::{EMPTY, order};
use crate::service::saved_session;
use crate::state::empty;

const OLD_ADDRESS: &str = "@dafx-review@original-key";
const NEW_ADDRESS: &str = "@dafx-v2-review@original-key";

fn mark() -> Value {
    json!({"contract": "dafx.agent-state", "version": "2.0.0"})
}

/// An empty state of this version with the mark of the rules.
fn marked() -> Value {
    let mut state = empty("2.0.0");
    state["dafxSchema"] = mark();
    state
}

/// A state with one old turn.
fn old_talk() -> Value {
    with_history(json!([
        entry("request", "old-turn", "question"),
        entry("response", "old-turn", "answer"),
    ]))
}

fn model() -> FakeClient {
    FakeClient::new(["reply-1", "reply-2"].map(say))
}

fn agent(client: &FakeClient) -> DurableAgent {
    chat(client)
        .with_version(AddressVersion::V2)
        .with_old_sessions()
}

fn host_of(agent: DurableAgent, address: &str, saved: Option<&Value>) -> Host {
    let mut host = Host::of(agent, "original-key");
    host.entity = address.parse().unwrap();
    host.saved = saved.map(Value::to_string);
    host
}

fn host(client: &FakeClient, address: &str, saved: Option<&Value>) -> Host {
    host_of(agent(client), address, saved)
}

/// Nothing changed, and the model had no call.
fn check_untouched(host: &Host, client: &FakeClient, saved: Option<&Value>) {
    assert_eq!(host.saved.as_ref().map(|_| host.raw()).as_ref(), saved);
    assert_eq!(host.writes, 0);
    assert_eq!(client.calls(), 0);
}

fn turn() -> Value {
    json!({"message": "hello", "correlationId": "turn-1"})
}

#[tokio::test]
async fn test_registered_legacy_conversion_commits_at_original_address_and_survives_restart() {
    for version in OLD_VERSIONS {
        let (client, source) = (model(), empty(version));
        let mut old = host(&client, OLD_ADDRESS, Some(&source));
        let answer = old.call("run", Some(turn())).await.unwrap();
        let upgraded = old.raw();
        assert_eq!(upgraded["schemaVersion"], "2.0.0");
        assert_eq!(upgraded["dafxSchema"], mark());
        assert_eq!(saved_session(&old)["session_id"], OLD_ADDRESS);
        assert_eq!(upgraded["data"].get("migration"), None);
        assert_eq!(client.calls(), 1);

        let cold = model();
        let mut restarted = host(&cold, OLD_ADDRESS, Some(&upgraded));
        assert_eq!(restarted.call("run", Some(turn())).await.unwrap(), answer);
        check_untouched(&restarted, &cold, Some(&upgraded));
    }
}

#[tokio::test]
async fn test_successful_processing_stamps_current_schema_without_address_replacement() {
    for source in [Some(empty("1.1.0")), Some(empty("2.0.0")), None] {
        let mut host = host(&model(), NEW_ADDRESS, source.as_ref());
        host.say("hello", "turn-1").await;
        assert_eq!(saved_session(&host)["session_id"], NEW_ADDRESS);
        assert_eq!(host.raw()["schemaVersion"], "2.0.0");
        assert_eq!(host.raw()["dafxSchema"], mark());
    }
}

fn size(state: &Value) -> u64 {
    state.to_string().len() as u64
}

fn limited(client: &FakeClient, bytes: u64) -> DurableAgent {
    let rules = Retention::new().with_budget(StateBudget::Bytes(bytes));
    agent(client).with_retention(rules)
}

#[tokio::test]
async fn test_reset_budget_measures_the_complete_marked_sdk_commit() {
    let size = size(&marked());
    for source in [None, Some(empty("2.0.0"))] {
        for (bytes, is_enough) in [(size - 1, false), (size, true), (size + 1, true)] {
            let client = model();
            let mut host = host_of(limited(&client, bytes), NEW_ADDRESS, source.as_ref());
            let result = host.call("reset", None).await;
            assert_eq!(result.is_ok(), is_enough);
            if is_enough {
                assert_eq!(host.raw(), marked());
                assert_eq!(client.calls(), 0);
            } else {
                check_untouched(&host, &client, source.as_ref());
            }
        }
    }
}

/// The limit counts the mark, too: the smallest budget is the one whose upper mark (85 %) is just above the size of the state.
#[tokio::test]
async fn test_run_retention_measures_the_complete_marked_sdk_commit() {
    for source in [None, Some(empty("2.0.0"))] {
        let clock = ManualClock::new();
        let run = async |bytes: u64| {
            let agent = limited(&model(), bytes).with_clock(Arc::new(clock.clone()));
            let mut host = host_of(agent, NEW_ADDRESS, source.as_ref());
            host.call("run", Some(turn())).await.map(|_| host.raw())
        };
        let state = run(1_000_000).await.unwrap();
        assert_eq!(state["dafxSchema"], mark());
        let enough = (size(&state) + 1) * 100 / 85 + 1;
        let same = run(enough).await.unwrap();
        assert_eq!(size(&same), size(&state));
        let error = run(enough - 3).await.unwrap_err();
        assert_eq!(StateCapacityError::of(&error).unwrap().size, size(&state));
    }
}

/// An old conversation after its upgrade at its own address.
fn upgraded(source: &Value) -> Value {
    let migration =
        Migration::new(OLD_ADDRESS, "upgrade", "in-place").with_turns(OldTurns::Cutover);
    let mut state = json!(apply(source, &migration).unwrap().json());
    state["data"].as_object_mut().unwrap().remove("migration");
    state["dafxSchema"] = mark();
    state
}

#[tokio::test]
async fn test_in_place_conversion_budget_excludes_export_binding_and_includes_schema_marker() {
    let source = old_talk();
    let size = size(&upgraded(&source));
    for (bytes, is_enough) in [(size - 1, false), (size, true), (size + 1, true)] {
        let client = model();
        let mut host = host_of(limited(&client, bytes), OLD_ADDRESS, Some(&source));
        // It has nothing to remove, so it only reads.
        let result = host.call("expire_responses", None).await;
        if is_enough {
            assert_eq!(result.unwrap(), Some(json!(0)));
        } else {
            let error = result.unwrap_err();
            assert_eq!(StateCapacityError::of(&error).unwrap().size, size);
        }
        check_untouched(&host, &client, Some(&source));
    }
}

/// An order for the new address of the conversation.
fn order_here() -> Value {
    let mut order = order(&empty("1.1.0"));
    order["destinationSessionId"] = NEW_ADDRESS.into();
    order
}

#[tokio::test]
async fn test_export_import_accepts_empty_two_phase_destination_and_protects_committed_binding() {
    for is_initialized in [false, true] {
        let client = model();
        let mut new = host(&client, NEW_ADDRESS, None);
        if is_initialized {
            new.reset().await;
            assert_eq!(new.raw(), marked());
        }
        let order = order_here();
        let result = new.call("migrate", Some(order.clone())).await.unwrap();
        let committed = new.raw();
        let binding = &committed["data"]["migration"];
        assert_eq!(binding["destinationSessionId"], NEW_ADDRESS);
        assert_eq!(committed["dafxSchema"], mark());

        let mut restarted = host(&client, NEW_ADDRESS, Some(&committed));
        let again = restarted
            .call("migrate", Some(order.clone()))
            .await
            .unwrap();
        assert_eq!(again, result);
        let mut changed = order;
        changed["migrationId"] = "different-migration".into();
        restarted.call("migrate", Some(changed)).await.unwrap_err();
        check_untouched(&restarted, &client, Some(&committed));
    }
}

#[tokio::test]
async fn test_schema_metadata_does_not_make_occupied_migration_destinations_empty() {
    let mut root = marked();
    root["extensionData"] = json!({"application": false});
    let mut data = marked();
    data["data"]["application"] = json!({"retained": []});
    let mut session = marked();
    session["data"]["session"] = json!({"session_id": NEW_ADDRESS, "state": {}});
    let mut host_with_turn = host(&model(), NEW_ADDRESS, None);
    host_with_turn.say("hello", "turn-1").await;
    let mut receipt = host_with_turn.raw();
    receipt["data"]["conversationHistory"] = json!([]);
    receipt["data"].as_object_mut().unwrap().remove("session");

    for source in [root, data, session, receipt] {
        let client = model();
        let mut host = host(&client, NEW_ADDRESS, Some(&source));
        let error = host.call("migrate", Some(order_here())).await.unwrap_err();
        assert!(error.to_string().contains(EMPTY), "{error}");
        check_untouched(&host, &client, Some(&source));
    }
}

#[tokio::test]
async fn test_bad_metadata_rejects_all_operations_without_state_or_model_effects() {
    for metadata in [
        json!(null),
        json!({}),
        json!([]),
        json!("2.0.0"),
        json!({"contract": "other", "version": "2.0.0"}),
        json!({"contract": "dafx.agent-state", "version": "3.0.0"}),
    ] {
        let mut source = empty("2.0.0");
        source["dafxSchema"] = metadata;
        for operation in ["run", "reset", "expire_responses", "delete"] {
            let client = model();
            let mut host = host(&client, OLD_ADDRESS, Some(&source));
            let input = (operation == "run").then(turn);
            let error = host.call(operation, input).await.unwrap_err();
            assert!(error.to_string().contains("metadata"), "{error}");
            check_untouched(&host, &client, Some(&source));
        }
    }
}

#[tokio::test]
async fn test_unknown_version_rejects_before_version_sensitive_decode() {
    for version in [
        json!(null),
        json!(true),
        json!(2),
        json!("2.1.0"),
        json!("3.0.0"),
        json!("unknown"),
    ] {
        let source = json!({
            "schemaVersion": version, "data": {"conversationHistory": "not a history"},
        });
        let client = model();
        let mut host = host(&client, OLD_ADDRESS, Some(&source));
        // The request is wrong, too, but the state comes first.
        let error = host.call("run", Some(json!("no request"))).await;
        let error = error.unwrap_err().to_string();
        assert!(error.contains("schemaVersion"), "{error}");
        check_untouched(&host, &client, Some(&source));
    }
}

#[tokio::test]
async fn test_populated_legacy_cutover_preserves_history_and_protects_only_committed_new_attempts()
{
    for version in OLD_VERSIONS {
        for is_late in [false, true] {
            for is_failed in [false, true] {
                let mut source = old_talk();
                source["schemaVersion"] = version.into();
                let id = if is_late { "old-turn" } else { "new-turn" };
                let error = || Error::new(ErrorKind::ChatClient, "the model is not there");
                let client = if is_failed {
                    FakeClient::new([Reply::Broken(Vec::new(), error())])
                } else {
                    model()
                };
                let request = json!({"message": "hello", "correlationId": id});
                let mut old = host(&client, OLD_ADDRESS, Some(&source));
                let answer = old.call("run", Some(request.clone())).await.unwrap();
                assert_eq!(client.calls(), 1);
                let state = old.raw();
                let receipts = state["data"]["completionReceipts"].as_object().unwrap();
                assert_eq!(receipts.len(), 1);
                let outcome = if is_failed { "failed" } else { "succeeded" };
                assert_eq!(receipts[id]["outcome"], outcome);
                let history = state["data"]["conversationHistory"].as_array().unwrap();
                assert_eq!(json!(history[..2]), source["data"]["conversationHistory"]);

                let cold = model();
                let mut restarted = host(&cold, OLD_ADDRESS, Some(&state));
                let again = restarted.call("run", Some(request)).await.unwrap();
                assert_eq!(again, answer);
                check_untouched(&restarted, &cold, Some(&state));
                if !is_late {
                    // Nobody proved the old turn, so it runs again.
                    restarted.say("hello", "old-turn").await;
                    assert_eq!(cold.calls(), 1);
                }
            }
        }
    }
}

#[tokio::test]
async fn test_cutover_does_not_authorize_other_ambiguous_state() {
    let changes: [fn(&mut Value); 5] = [
        |state| {
            let time = "2024-01-01T00:00:00Z";
            state["data"]["truncation"] = json!({
                "evictedMessageCount": 1, "firstEvictedAt": time, "lastEvictedAt": time,
            });
        },
        |state| state["data"]["ingestedPositions"] = json!({"producer": 1}),
        |state| {
            state["data"]["session"] = json!({"session_id": "different-address", "state": {}});
        },
        |state| state["data"]["pythonIngestion"] = json!({}),
        |state| state["data"]["conversationHistory"][0]["$type"] = "unknown".into(),
    ];
    for change in changes {
        let mut source = old_talk();
        change(&mut source);
        let client = model();
        let mut host = host(&client, OLD_ADDRESS, Some(&source));
        host.call("run", Some(turn())).await.unwrap_err();
        check_untouched(&host, &client, Some(&source));
    }
}

fn with_proof(client: &FakeClient, proof: &OldProof) -> DurableAgent {
    let proof = proof.clone();
    let agent = chat(client).with_version(AddressVersion::V2);
    agent.with_old_proofs(move |_, _| Ok(proof.clone()))
}

#[tokio::test]
async fn test_invalid_supplied_evidence_rejects_before_request_decode_or_effects() {
    for wrong in [json!(null), json!([]), json!({})] {
        for proof in [
            OldProof {
                turns: Some(wrong.clone()),
                ..OldProof::default()
            },
            OldProof {
                inputs: Some(wrong.clone()),
                ..OldProof::default()
            },
        ] {
            for source in [empty("1.1.0"), old_talk()] {
                let client = model();
                let agent = with_proof(&client, &proof);
                let mut host = host_of(agent, OLD_ADDRESS, Some(&source));
                let error = host.call("run", Some(json!("no request"))).await;
                let error = error.unwrap_err().to_string();
                assert!(error.contains("evidence requires exactly"), "{error}");
                check_untouched(&host, &client, Some(&source));
            }
        }
    }
    // A program that cannot find the proof now must not go on without it.
    let client = model();
    let agent = chat(&client).with_version(AddressVersion::V2);
    let agent = agent.with_old_proofs(|_, _| Err(Error::other("the journal is not there")));
    let source = old_talk();
    let mut host = host_of(agent, OLD_ADDRESS, Some(&source));
    host.call("run", Some(turn())).await.unwrap_err();
    check_untouched(&host, &client, Some(&source));
}

#[tokio::test]
async fn test_omitted_evidence_and_empty_mapping_intentionally_start_cutover() {
    let source = old_talk();
    let client = FakeClient::new(["one", "two"].map(say));
    for agent in [agent(&client), with_proof(&client, &OldProof::default())] {
        let mut host = host_of(agent, OLD_ADDRESS, Some(&source));
        host.call("run", Some(turn())).await.unwrap();
        let data = &host.raw()["data"];
        let receipts = data["completionReceipts"].as_object().unwrap();
        assert_eq!(receipts.keys().collect::<Vec<_>>(), ["turn-1"]);
        assert_eq!(data["terminalResults"].get("old-turn"), None);
    }
    assert_eq!(client.calls(), 2);
}

#[tokio::test]
async fn test_cutover_preserves_valid_session_and_opaque_json_without_recovering_old_completions() {
    let mut source = old_talk();
    source["data"]["session"] = json!({
        "session_id": OLD_ADDRESS,
        "state": {"customer": {"retained": [false, 1, null]}},
        "service_session_id": {"provider": "opaque-continuation"},
    });
    source["extensionData"] = json!({"customer": {"preserved": true}});
    let new = upgraded(&source);
    assert_eq!(new["data"]["session"], source["data"]["session"]);
    assert_eq!(new["data"]["completionReceipts"], json!({}));
    assert_eq!(new["data"]["terminalResults"], json!({}));

    let plain = Plain::say("reply-1").durable();
    let agent = plain.with_version(AddressVersion::V2).with_old_sessions();
    let mut host = host_of(agent, OLD_ADDRESS, Some(&source));
    host.say("hello", "turn-1").await;
    let state = host.raw();
    assert_eq!(state["extensionData"], source["extensionData"]);
    let session = &state["data"]["session"];
    let old = &source["data"]["session"];
    assert_eq!(session["service_session_id"], old["service_session_id"]);
    assert_eq!(session["state"]["customer"], old["state"]["customer"]);
    assert_eq!(state["data"]["completionReceipts"].get("old-turn"), None);
}

#[tokio::test]
async fn test_evidence_backed_legacy_conversion_does_not_invent_completion_time() {
    let source = old_talk();
    let completed = "2024-01-03T04:05:06+00:00";
    let agent = |client: &FakeClient| {
        let agent = chat(client).with_version(AddressVersion::V2);
        agent.with_old_proofs(move |snapshot, address| {
            assert_eq!(address, OLD_ADDRESS);
            let mut result = result("old-turn", "succeeded");
            result["completedAt"] = completed.into();
            Ok(OldProof {
                turns: Some(turns(&json!(snapshot), &[result])),
                ..OldProof::default()
            })
        })
    };
    let mut new = host_of(agent(&model()), OLD_ADDRESS, Some(&source));
    new.say("hello", "turn-1").await;
    let receipts = &new.raw()["data"]["completionReceipts"];
    assert_eq!(receipts["old-turn"]["completedAt"], completed);

    // A late retry of the old turn gets its old answer, and saves the new version of the state.
    let client = model();
    let mut late = host_of(agent(&client), OLD_ADDRESS, Some(&source));
    assert_eq!(
        late.say("hello", "old-turn").await.text(),
        "original result"
    );
    assert_eq!(late.raw()["schemaVersion"], "2.0.0");
    assert_eq!(client.calls(), 0);
}

/// The scheduler saves the state and the answer together, or none of them.
#[tokio::test]
async fn test_failed_write_does_not_commit_upgrade_and_retry_reconverts_after_restart() {
    let source = old_talk();
    host(&model(), OLD_ADDRESS, Some(&source))
        .say("hello", "turn-1")
        .await;
    // The write is lost, so the next worker gets the old state again.
    let mut restarted = host(&model(), OLD_ADDRESS, Some(&source));
    assert_eq!(restarted.say("hello", "turn-1").await.text(), "reply-1");
    assert_eq!(restarted.raw()["schemaVersion"], "2.0.0");
}

#[test]
fn test_readers_reject_incompatible_metadata_without_projection() {
    for version in ["1.1.0", "2.0.0"] {
        let mut state = empty(version);
        state["dafxSchema"] = json!({"contract": "future-contract", "version": version});
        let error = SavedState::from_json(state).unwrap_err().to_string();
        assert!(error.contains("metadata"), "{error}");
    }
}

#[tokio::test]
async fn test_current_registry_noop_is_detached_and_idle_legacy_state_is_not_written() {
    for source in [marked(), empty("1.1.0"), old_talk()] {
        let client = model();
        let mut host = host(&client, OLD_ADDRESS, Some(&source));
        let expired = host.call("expire_responses", None).await.unwrap();
        assert_eq!(expired, Some(json!(0)));
        check_untouched(&host, &client, Some(&source));
    }
    // An upgrade of the same state gives the same state.
    assert_eq!(upgraded(&old_talk()), upgraded(&old_talk()));
    assert_eq!(digest(&upgraded(&old_talk())).len(), 64);
}

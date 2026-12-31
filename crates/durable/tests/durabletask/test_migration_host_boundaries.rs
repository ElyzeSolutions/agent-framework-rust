//! Port of `test_migration_host_boundaries.py`: the operation `migrate` of a new entity.

use agent_framework_durable::HistoryMode;
use agent_framework_durable::durabletask::wire::operation_result::ResultType;
use agent_framework_durable::durabletask::wire::{EntityBatchRequest, OperationRequest};
use agent_framework_durable::worker::{Runner, Tasks};
use agent_framework_testkit::{FakeClient, in_time, say};
use serde_json::{Value, json};
use std::sync::Arc;

use crate::host::{Host, Plain, chat};
use crate::migration::{OLD_VERSIONS, SESSION, failed, source};
use crate::moved::{
    BINDING, DESTINATION, EMPTY, Program, WRONG_SESSION, migrated, nothing, order, proven_order,
    with_binding,
};
use crate::service::saved_session;
use crate::state::empty;

fn structured() -> Value {
    json!({
        "conversation_id": "c", "response_id": "r", "future_id": "opaque",
        "metadata": {"type": "message", "values": [null, false, 0, 1.5, {}, [], "雪"]},
    })
}

#[tokio::test]
async fn test_registered_dt_factory_migrate_uses_real_entity_boundary_without_model_or_core_decode()
{
    for version in OLD_VERSIONS {
        for service_id in [
            json!(null),
            json!(""),
            json!(" \t\n"),
            json!(" provider-id "),
            json!({}),
            json!({"conversation": "provider-id"}),
            structured(),
        ] {
            let mut source = source();
            source["schemaVersion"] = version.into();
            source["data"]["session"] = json!({
                "session_id": SESSION,
                "service_session_id": service_id,
                "state": {"typed": {"type": "message", "opaque": [null, false, 0]}},
                "futureSession": {"keep": [1]},
            });
            let result = failed("done");
            let client = FakeClient::new([say("unused")]);
            let mut tasks = Tasks::new();
            chat(&client).register(&mut tasks).unwrap();
            let batch = EntityBatchRequest {
                instance_id: DESTINATION.to_owned(),
                operations: vec![OperationRequest {
                    operation: "migrate".to_owned(),
                    input: Some(proven_order(&source, std::slice::from_ref(&result)).to_string()),
                    ..OperationRequest::default()
                }],
                ..EntityBatchRequest::default()
            };
            let done = in_time(Runner::new(Arc::new(tasks)).entity(batch))
                .await
                .unwrap();
            let Some(ResultType::Success(answer)) = &done.results[0].result_type else {
                panic!("{:?}", done.results[0]);
            };
            let read = |text: Option<&str>| serde_json::from_str::<Value>(text.unwrap()).unwrap();
            assert_eq!(read(answer.result.as_deref()), migrated());
            let data = &read(done.entity_state.as_deref())["data"];
            assert_eq!(data["migration"]["destinationSessionId"], DESTINATION);
            assert_eq!(data["migration"]["sourceSessionId"], SESSION);
            assert_eq!(
                data["terminalResults"]["done"]["response"],
                result["response"]
            );
            assert_eq!(data["session"], source["data"]["session"]);
            assert_eq!(client.calls(), 0);
        }
    }
}

#[tokio::test]
async fn test_agent_entity_migrate_rejects_identity_mismatches_before_write() {
    for (field, value, text) in [
        (
            "destinationSessionId",
            json!("@dafx-review@other"),
            "destinationSessionId does not match",
        ),
        (
            "sourceSessionId",
            json!(DESTINATION),
            "requires a separately addressed destination",
        ),
        (
            "migrationId",
            json!(""),
            "migrationId must be a nonblank string",
        ),
        (
            "unexpected",
            json!(true),
            "complete explicit source and destination request",
        ),
    ] {
        let mut order = order(&nothing());
        order[field] = value;
        Program::new(None)
            .refuse("migrate", Some(order), text)
            .await;
    }
    // An order without one of its fields, and no order at all.
    let text = "complete explicit source and destination request";
    for field in ["source", "sourceDigest", "sourceSessionId", "migrationId"] {
        let mut order = order(&nothing());
        order.as_object_mut().unwrap().remove(field);
        Program::new(None)
            .refuse("migrate", Some(order), text)
            .await;
    }
    for input in [None, Some(json!([])), Some(json!("order"))] {
        Program::new(None).refuse("migrate", input, text).await;
    }
}

#[tokio::test]
async fn test_migration_rejects_legacy_entry_discriminator_without_repair() {
    for version in OLD_VERSIONS {
        for entry in [json!({}), json!({"$type": "future-entry"})] {
            let mut source = empty(version);
            source["data"]["conversationHistory"] = json!([entry]);
            let order = proven_order(&source, &[]);
            let text = "$type is missing or unsupported";
            Program::new(None)
                .refuse("migrate", Some(order), text)
                .await;
        }
    }
}

#[tokio::test]
async fn test_agent_entity_migrate_rejects_reserved_ingestion_without_write() {
    let messages = json!({"accepted": ["a".repeat(64)]});
    for version in OLD_VERSIONS {
        for notes in [
            json!(null),
            json!({}),
            json!({"profile": "foreign", "version": 1, "messages": messages}),
            json!({"profile": "agent-framework-python.ingestion", "version": 1, "messages": messages}),
        ] {
            let mut source = empty(version);
            source["data"]["pythonIngestion"] = notes;
            let text = "Legacy data contains reserved pythonIngestion metadata";
            let order = order(&source);
            Program::new(None)
                .refuse("migrate", Some(order), text)
                .await;
        }
    }
}

#[tokio::test]
async fn test_agent_entity_migrate_rejects_invalid_session_without_side_effects() {
    let states = [
        json!([]),
        json!(null),
        json!(7),
        json!(false),
        json!("opaque"),
    ];
    let ids = [
        json!([]),
        json!(["provider-id"]),
        json!(7),
        json!(1.5),
        json!(false),
        json!(true),
    ];
    for version in OLD_VERSIONS {
        let states = states.iter().map(|value| ("state", value));
        let ids = ids.iter().map(|value| ("service_session_id", value));
        for (field, value) in states.chain(ids) {
            let mut source = empty(version);
            source["data"]["session"] = json!({"session_id": SESSION, field: value});
            let text = format!("Legacy session.{field} must be");
            let order = proven_order(&source, &[]);
            Program::new(None)
                .refuse("migrate", Some(order), &text)
                .await;
        }
    }
}

#[tokio::test]
async fn test_migration_cold_host_restores_structured_service_id_without_provider_io() {
    for version in OLD_VERSIONS {
        for service_id in [json!({}), structured()] {
            let mut source = empty(version);
            source["data"]["session"] = json!({
                "session_id": SESSION,
                "service_session_id": service_id,
                "state": {"external-store": {"provider-key": "original", "nested": [null, false, 0]}},
                "futureSession": {"keep": [1]},
            });
            let program = Program::after(&proven_order(&source, &[])).await;
            program.check_idle();
            assert_eq!(saved_session(&program.host), source["data"]["session"]);

            let agent = Plain::say("reply-1");
            let durable = agent.durable().with_history(HistoryMode::default());
            let mut cold = Host::of(durable, "dest-session").with_state(&program.host.raw());
            cold.say("question", "fresh").await;
            let requests = agent.requests.lock().unwrap();
            let session = requests[0].session.as_ref().unwrap();
            assert_eq!(session.id(), SESSION);
            assert_eq!(session.service_id(), Some(service_id));
            let own = &json!(session)["state"]["external-store"];
            assert_eq!(*own, source["data"]["session"]["state"]["external-store"]);
        }
    }
}

#[tokio::test]
async fn test_agent_entity_migrate_rejects_malformed_existing_backing_before_write() {
    for (raw, text) in [
        (json!(false), "JSON object"),
        (json!([]), "JSON object"),
        (nothing(), "read-only"),
        (
            json!({"schemaVersion": "2.0.0", "data": {"conversationHistory": []}}),
            "terminalResults",
        ),
    ] {
        let order = order(&nothing());
        Program::new(Some(raw))
            .refuse("migrate", Some(order), text)
            .await;
    }
}

#[tokio::test]
async fn test_migration_idempotency_survives_cold_reload_without_refreshing_receipt_grace() {
    let source = source();
    let mut order = proven_order(&source, &[failed("done")]);
    let first = Program::after(&order).await;
    let result = first.data()["terminalResults"]["done"].clone();

    let mut cold = first.restarted();
    cold.take_again(&order).await;
    cold.check_idle();
    assert_eq!(cold.say("fresh").await.text(), "reply-1");
    let data = cold.data();
    assert_eq!(data["terminalResults"]["done"], result);
    assert_eq!(data["completionReceipts"]["done"]["outcome"], "failed");
    assert_eq!(data["terminalResults"]["fresh"]["outcome"], "succeeded");
    assert_eq!(cold.client.calls(), 1);

    order["ownershipTransferId"] = "transfer-2".into();
    cold.restarted().refuse("migrate", Some(order), EMPTY).await;
}

#[tokio::test]
async fn test_migration_preserves_source_session_identity_for_later_external_history_runs() {
    let mut source = nothing();
    source["data"]["session"] = json!({
        "session_id": SESSION,
        "state": {"external-store": {"provider-key": "original", "nested": [1]}},
    });
    let order = proven_order(&source, &[]);
    let mut program = Program::after(&order).await;
    for turn in ["fresh-1", "fresh-2"] {
        program = program.restarted();
        assert_eq!(program.say(turn).await.text(), "reply-1");
        program.check_old_session();
        assert_eq!(
            saved_session(&program.host)["state"]["external-store"],
            source["data"]["session"]["state"]["external-store"]
        );
    }
    program.take_again(&order).await;
    let question = program.client.requests()[0].messages.clone();
    assert_eq!(question.visible().last().unwrap().text(), "follow-up");
}

#[tokio::test]
async fn test_invalid_committed_migration_binding_blocks_provider_access() {
    for (field, value) in [
        ("destinationSessionId", json!("@other@entity")),
        ("sourceSessionId", json!("")),
        ("sourceSessionId", json!(null)),
    ] {
        let raw = with_binding(|binding| binding[field] = value).await;
        Program::new(Some(raw)).refuse_turn(WRONG_SESSION).await;
    }
}

#[tokio::test]
async fn test_malformed_migration_binding_rejects_before_any_turn_write() {
    for field in BINDING {
        for value in [json!(null), json!(""), json!(" ")] {
            let raw = with_binding(|binding| binding[field] = value).await;
            Program::new(Some(raw)).refuse_turn(WRONG_SESSION).await;
        }
    }
}

#[tokio::test]
async fn test_partial_or_non_object_migration_metadata_fails_closed() {
    for binding in [
        json!(null),
        json!([]),
        json!("not-an-object"),
        json!({}),
        json!({"sourceSessionId": SESSION}),
    ] {
        let mut raw = empty("2.0.0");
        raw["data"]["migration"] = binding;
        Program::new(Some(raw)).refuse_turn(WRONG_SESSION).await;
    }
}

#[tokio::test]
async fn test_request_digest_must_be_lowercase_sha256() {
    for digest in [
        json!("A".repeat(64)),
        json!("g".repeat(64)),
        json!("a".repeat(63)),
        json!("a".repeat(65)),
        json!(7),
        json!(true),
    ] {
        let raw = with_binding(|binding| binding["requestDigest"] = digest).await;
        Program::new(Some(raw)).refuse_turn(WRONG_SESSION).await;
    }
}

#[tokio::test]
async fn test_malformed_binding_blocks_control_operations() {
    let mut raw = empty("2.0.0");
    raw["data"]["migration"] = json!({"sourceSessionId": SESSION});
    for (operation, input) in [
        ("reset", None),
        ("expire_responses", None),
        ("migrate", Some(order(&nothing()))),
    ] {
        let mut program = Program::new(Some(raw.clone()));
        program.refuse(operation, input, WRONG_SESSION).await;
    }
}

#[tokio::test]
async fn test_missing_committed_binding_field_blocks_run() {
    for field in BINDING {
        let remove = |binding: &mut Value| drop(binding.as_object_mut().unwrap().remove(field));
        let raw = with_binding(remove).await;
        Program::new(Some(raw)).refuse_turn(WRONG_SESSION).await;
    }
}

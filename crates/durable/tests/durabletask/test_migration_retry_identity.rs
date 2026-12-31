//! Port of `test_migration_retry_identity.py`: the same order again, and what may not change in between.

use agent_framework_core::types::Message;
use serde_json::{Value, json};

use crate::migration::{SESSION, failed, inputs, source, turns};
use crate::moved::{EMPTY, Program, WRONG_SESSION, nothing, order, with_binding};
use crate::service::saved_session;

const WRONG_BINDING: &str = "Committed migration binding does not match the retry request";
const OTHER: &str = "another-provider:source-session";
const JOURNALS: [&str; 6] = [
    "omitted",
    "null",
    "empty",
    "populated",
    "delivery-only",
    "completion-only",
];

fn accepted(id: &str) -> Message {
    let mut message = Message::user("accepted input");
    message.message_id = Some(id.into());
    message
}

/// An order with these proofs.
fn order_with(journals: &str) -> Value {
    let is_full = journals == "populated";
    let source = if is_full { source() } else { nothing() };
    let mut order = order(&source);
    if matches!(journals, "empty" | "populated" | "delivery-only") {
        // The first message is the one in the old conversation.
        let messages = [accepted("custom-id"), accepted("accepted-1")];
        let messages: &[Message] = if is_full { &messages } else { &[] };
        order["deliveryEvidence"] = inputs(&source, messages, None);
    }
    if matches!(journals, "empty" | "populated" | "completion-only") {
        let results = [failed("done")];
        let results: &[Value] = if is_full { &results } else { &[] };
        order["completionEvidence"] = turns(&source, results);
    }
    if journals == "null" {
        order["deliveryEvidence"] = Value::Null;
        order["completionEvidence"] = Value::Null;
    }
    order
}

/// Takes the state, changes what the program noted, and gives the same order to a new process.
async fn check_refused(journals: &str, change: impl FnOnce(&mut Value), text: &str) {
    let order = order_with(journals);
    let mut raw = Program::after(&order).await.host.raw();
    change(&mut raw["data"]);
    Program::new(Some(raw))
        .refuse("migrate", Some(order), text)
        .await;
}

#[tokio::test]
async fn test_matching_digest_rejects_changed_committed_identity() {
    for (field, value, text) in [
        ("id", "another-migration".to_owned(), WRONG_BINDING),
        ("sourceDigest", "b".repeat(64), WRONG_BINDING),
        ("sourceSessionId", OTHER.to_owned(), WRONG_SESSION),
        (
            "ownershipTransferId",
            "another-transfer".to_owned(),
            WRONG_BINDING,
        ),
    ] {
        check_refused(
            "populated",
            |data| data["migration"][field] = value.into(),
            text,
        )
        .await;
    }
}

#[tokio::test]
async fn test_consistently_changed_source_still_rejects_original_retry() {
    let change = |data: &mut Value| {
        data["migration"]["sourceSessionId"] = OTHER.into();
        data["session"]["session_id"] = OTHER.into();
    };
    check_refused("populated", change, WRONG_BINDING).await;
}

#[tokio::test]
async fn test_matching_digest_requires_every_supplied_evidence_id() {
    for journals in ["empty", "populated"] {
        for field in ["evidenceId", "completionEvidenceId"] {
            let replace = |data: &mut Value| {
                assert!(data["migration"][field].is_string());
                data["migration"][field] = "another-evidence-journal".into();
            };
            check_refused(journals, replace, WRONG_BINDING).await;
            let remove = |data: &mut Value| {
                let binding = data["migration"].as_object_mut().unwrap();
                binding.remove(field).unwrap();
            };
            check_refused(journals, remove, WRONG_BINDING).await;
        }
    }
}

#[tokio::test]
async fn test_matching_digest_rejects_evidence_id_absent_from_request() {
    for journals in ["omitted", "null"] {
        for field in ["evidenceId", "completionEvidenceId"] {
            let add = |data: &mut Value| {
                assert_eq!(data["migration"].get(field), None);
                data["migration"][field] = "unrequested-evidence-journal".into();
            };
            check_refused(journals, add, WRONG_BINDING).await;
        }
    }
}

#[tokio::test]
async fn test_wrong_committed_destination_is_rejected_by_runtime_preoperation_guard() {
    let change =
        |data: &mut Value| data["migration"]["destinationSessionId"] = "@other@destination".into();
    check_refused("populated", change, WRONG_SESSION).await;
}

#[tokio::test]
async fn test_registered_backend_migrate_rejects_changed_source_binding_without_write() {
    let raw = with_binding(|binding| binding["sourceSessionId"] = OTHER.into()).await;
    let order = order(&nothing());
    Program::local(Some(raw))
        .refuse("migrate", Some(order), WRONG_SESSION)
        .await;
}

#[tokio::test]
async fn test_stored_session_binding_rejects_before_operation_without_mutation() {
    let order = order(&nothing());
    let taken = Program::after(&order).await.host.raw();
    for session in [
        None,
        Some(json!({"session_id": OTHER, "state": {}})),
        Some(json!({"session_id": null, "state": {}})),
        Some(json!({"session_id": "", "state": {}})),
        Some(json!({"session_id": " \t\n", "state": {}})),
        Some(json!({"session_id": 7, "state": {}})),
        // A state inside of the session does not take the place of its id.
        Some(json!({"state": {"external": {"key": "original"}}})),
        Some(json!({})),
    ] {
        let mut raw = taken.clone();
        match session {
            Some(session) => raw["data"]["session"] = session,
            None => raw["data"]["migration"]["sourceSessionId"] = OTHER.into(),
        }
        for make in [Program::new, Program::local] {
            let mut program = make(Some(raw.clone()));
            program.refuse_turn(WRONG_SESSION).await;
            program.refuse("reset", None, WRONG_SESSION).await;
            program
                .refuse("expire_responses", None, WRONG_SESSION)
                .await;
            program
                .refuse("migrate", Some(order.clone()), WRONG_SESSION)
                .await;
        }
    }
}

#[tokio::test]
async fn test_reset_clears_local_session_but_preserves_migration_identity() {
    let order = order(&nothing());
    let mut program = Program::local(None);
    program.take(&order).await;
    let binding = program.data()["migration"].clone();
    program.host.reset().await;
    assert_eq!(program.data().get("session"), None);
    assert_eq!(program.data()["migration"], binding);
    program.check_idle();

    let mut program = Program::local(Some(program.host.raw()));
    let expired = program.host.call("expire_responses", None).await.unwrap();
    assert_eq!(expired, Some(json!(0)));
    program.take_again(&order).await;
    assert_eq!(program.host.writes, 0);
    assert_eq!(program.say("after-reset").await.text(), "reply-1");
    assert_eq!(program.client.calls(), 1);
    assert_eq!(saved_session(&program.host)["session_id"], SESSION);
    assert_eq!(program.data()["migration"], binding);

    // A store of the program still gets the id of the old session.
    let mut program = program.restarted();
    assert_eq!(program.say("after-reset-external").await.text(), "reply-1");
    program.check_old_session();
    assert_eq!(program.data()["migration"], binding);
}

#[tokio::test]
async fn test_changed_request_still_rejects_nonempty_destination() {
    let order = order_with("populated");
    let program = Program::after(&order).await;
    let changes: [fn(&mut Value); 4] = [
        |order| order["source"]["exportExtension"] = json!({"changed": true}),
        |order| order["ownershipTransferId"] = "different-request-transfer".into(),
        |order| order["deliveryEvidence"]["evidenceId"] = "different-request-journal".into(),
        |order| order["completionEvidence"]["evidenceId"] = "different-request-journal".into(),
    ];
    for change in changes {
        let mut changed = order.clone();
        change(&mut changed);
        program
            .restarted()
            .refuse("migrate", Some(changed), EMPTY)
            .await;
    }
}

#[tokio::test]
async fn test_exact_retry_preserves_binding_and_grace_across_two_later_runs() {
    for journals in JOURNALS {
        let order = order_with(journals);
        let taken = Program::after(&order).await;
        let data = taken.data();
        let binding = &data["migration"];
        let has_inputs = matches!(journals, "empty" | "populated" | "delivery-only");
        let expected = has_inputs.then(|| json!("operator-journal-1"));
        assert_eq!(binding.get("evidenceId"), expected.as_ref());
        let has_turns = matches!(journals, "empty" | "populated" | "completion-only");
        let expected = has_turns.then(|| json!("completion-journal-1"));
        assert_eq!(binding.get("completionEvidenceId"), expected.as_ref());

        let mut program = taken.restarted();
        program.take_again(&order).await;
        program.check_idle();
        for turn in ["after-migration-1", "after-migration-2"] {
            program = program.restarted();
            assert_eq!(program.say(turn).await.text(), "reply-1");
            program.check_old_session();
            let new = program.data();
            assert_eq!(new["migration"], *binding);
            for list in ["terminalResults", "completionReceipts"] {
                assert_eq!(new[list].get("done"), data[list].get("done"), "{list}");
            }
            program.take_again(&order).await;
            assert_eq!(program.client.calls(), 1);
            program.check_old_session();
        }
    }
}

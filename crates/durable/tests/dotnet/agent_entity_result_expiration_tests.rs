//! The removal of an answer at the end of its time.

use std::time::Duration;

use serde_json::{Value, json};

use crate::entity::{CHECK, Entity, add, at, due, imported, old, text, time};

#[tokio::test]
async fn successful_run_schedules_cleanup_and_cold_due_turn_persists_unavailable_async() {
    let mut entity = Entity::new(None);
    entity.run("request", 2).await;
    assert_eq!(entity.signals.len(), 1);
    let signal = entity.signals[0].clone();
    assert_eq!(due(&signal), at(2));

    entity.go_to(at(2));
    entity.deliver(&signal).await;
    assert_eq!(entity.answers(), [""; 0]);
    let receipt = entity.receipt("request");
    assert_eq!(receipt["resultState"], "unavailable");
    let times = ["completedAt", "resultExpiresAt", "resultUnavailableAt"];
    assert_eq!(
        times.map(|name| time(&receipt[name])),
        [at(0), at(2), at(2)]
    );
    assert_eq!(entity.data().get("expirationTimeUtc"), None);
    assert_eq!(entity.signals.len(), 1);
}

#[tokio::test]
async fn oversized_retention_saturates_without_failing_after_execution_async() {
    let mut entity = Entity::new(None);
    entity.agent = entity.agent.clone().with_delivery_window(Duration::MAX);
    entity.go_to("9999-12-30T23:59:59Z".parse().unwrap());
    entity.try_run("request").await.unwrap();
    let last = time(&json!("9999-12-31T23:59:59.999999999Z"));
    assert_eq!(time(&entity.receipt("request")["resultExpiresAt"]), last);
    assert_eq!(entity.signals.len(), 1);
    assert_eq!(due(&entity.signals[0]), last);
}

#[tokio::test]
async fn imported_expired_outcomes_clean_without_model_or_deletion_and_stay_unavailable_async() {
    for (is_failed, outcome) in [(false, "succeeded"), (true, "failed")] {
        let state = imported(is_failed, at(-1));
        let mut entity = Entity::new(Some(state.clone()));
        entity.repair().await;
        assert_eq!(entity.answers(), [""; 0]);
        let receipt = entity.receipt("request").clone();
        assert_eq!(receipt["outcome"], outcome);
        let times = ["completedAt", "resultExpiresAt", "resultUnavailableAt"];
        assert_eq!(
            times.map(|name| time(&receipt[name])),
            [at(-2), at(-1), at(0)]
        );
        assert_eq!(receipt["resultState"], "unavailable");
        assert_eq!(receipt["future"], json!({"flag": false, "value": null}));
        for name in [
            "expirationTimeUtc",
            "historyBinding",
            "session",
            "ingestedPositions",
            "conversationHistory",
        ] {
            assert_eq!(entity.data()[name], state["data"][name], "{name}");
        }
        assert_eq!(entity.signals.len(), 0);

        let cleaned = entity.state.clone();
        entity.go_to(at(60));
        entity.repair().await;
        assert_eq!(entity.state, cleaned);
        let answer = entity.try_run("request").await.unwrap().unwrap();
        assert!(answer.to_string().contains("response_expired"));
        assert_eq!(entity.state, cleaned);
        assert_eq!(entity.model.calls(), 0);
    }
}

#[tokio::test]
async fn early_stale_and_new_generation_checks_use_current_deadline_and_clock_async() {
    for minutes in [-10, 0, 10] {
        let mut entity = Entity::new(Some(imported(false, at(20))));
        entity.go_to(at(minutes));
        entity.repair().await;
        assert_eq!(entity.signals.len(), 1);
        assert_eq!(due(&entity.signals[0]), at(20));
        let saved = entity.state.clone();
        entity.repair().await;
        assert_eq!(entity.state, saved);
        assert_eq!(entity.signals.len(), 1);
    }
}

#[tokio::test]
async fn early_scheduled_checks_with_backward_clock_advance_scheduling_without_expiring_payload_async()
 {
    let mut entity = Entity::new(Some(imported(false, at(20))));
    entity.repair().await;
    for check in 1..4 {
        let last = entity.signals.last().unwrap().clone();
        entity.deliver(&last).await;
        assert_eq!(entity.signals.len(), check + 1);
        assert_eq!(
            due(&entity.signals[check]),
            at(20 + i64::try_from(check).unwrap())
        );
        assert_eq!(entity.receipt("request")["resultState"], "available");
        assert_eq!(entity.answers(), ["request"]);
        entity.deliver_old(last.input.unwrap()).await;
    }
}

#[tokio::test]
async fn cleanup_reschedules_near_deadline_with_positive_delay_and_expires_only_due_results_async()
{
    let mut state = imported(false, at(-1));
    let soon = at(0) + chrono::TimeDelta::seconds(1);
    add(&mut state, "future", false, at(0), Some(soon));
    add(&mut state, "forever", false, at(0), None);
    let mut entity = Entity::new(Some(state));
    entity.repair().await;
    assert_eq!(entity.answers(), ["forever", "future"]);
    assert_eq!(entity.signals.len(), 1);
    let signal = entity.signals[0].clone();
    assert_eq!(due(&signal), at(1));

    entity.go_to(at(1));
    entity.deliver(&signal).await;
    assert_eq!(entity.answers(), ["forever"]);
    let receipts = entity.data()["completionReceipts"].as_object().unwrap();
    assert_eq!(receipts.len(), 3);
    assert_eq!(entity.signals.len(), 1);
}

#[tokio::test]
async fn batch_cleanup_persists_every_due_transition_and_schedules_only_next_deadline_async() {
    let mut state = imported(false, at(-1));
    for turn in 0..64 {
        let name = format!("due-{turn}");
        add(&mut state, &name, turn % 2 == 1, at(-2), Some(at(0)));
    }
    add(&mut state, "future", false, at(0), Some(at(5)));
    add(&mut state, "forever", false, at(0), None);
    let mut entity = Entity::new(Some(state.clone()));
    entity.repair().await;
    assert_eq!(entity.answers(), ["forever", "future"]);
    assert_eq!(entity.signals.len(), 1);
    assert_eq!(due(&entity.signals[0]), at(5));
    let receipts = entity.data()["completionReceipts"].as_object().unwrap();
    assert_eq!(receipts.len(), 67);
    for (turn, receipt) in receipts {
        let mut expected = state["data"]["completionReceipts"][turn].clone();
        if !["future", "forever"].contains(&turn.as_str()) {
            assert_eq!(time(&receipt["resultUnavailableAt"]), at(0));
            expected["resultState"] = "unavailable".into();
            expected["resultUnavailableAt"] = receipt["resultUnavailableAt"].clone();
        }
        assert_eq!(*receipt, expected);
    }

    let saved = entity.state.clone();
    entity.go_to(at(1));
    entity.repair().await;
    assert_eq!(entity.state, saved);
    assert_eq!(entity.signals.len(), 1);
}

#[tokio::test]
async fn successful_later_run_recovers_imported_expired_results_without_refreshing_their_ttl_async()
{
    let mut entity = Entity::new(Some(imported(false, at(-1))));
    entity.run("next", 7).await;
    assert_eq!(entity.answers(), ["next"]);
    let receipt = entity.receipt("request");
    assert_eq!(receipt["resultState"], "unavailable");
    assert_eq!(time(&receipt["resultExpiresAt"]), at(-1));
    assert_eq!(time(&entity.receipt("next")["resultExpiresAt"]), at(7));
}

#[tokio::test]
async fn missing_entity_cleanup_does_not_recreate_state_or_call_factory_async() {
    let mut entity = Entity::new(None);
    entity.repair().await;
    assert_eq!(entity.state, None);
    assert_eq!(entity.signals.len(), 0);
    assert_eq!(entity.model.calls(), 0);
}

#[tokio::test]
async fn old_scheduled_cleanup_cannot_expire_reused_correlation_in_new_generation_async() {
    let mut entity = Entity::new(None);
    entity.run("reused", 2).await;
    let signal = entity.signals[0].clone();
    entity.state = None;
    entity.go_to(at(1));
    entity.run("reused", 20).await;
    entity.go_to(due(&signal));
    entity.deliver_old(signal.input.unwrap()).await;
    assert_eq!(entity.receipt("reused")["resultState"], "available");
}

#[tokio::test]
async fn no_expiry_cleanup_preserves_state_and_schedules_nothing_async() {
    let mut state = imported(false, at(-1));
    add(&mut state, "request", false, at(0), None);
    let mut entity = Entity::new(Some(state.clone()));
    entity.go_to(at(500_000));
    entity.repair().await;
    assert_eq!(entity.state, Some(state));
    assert_eq!(entity.signals.len(), 0);
}

async fn refused(state: Value) {
    let mut entity = Entity::new(Some(state.clone()));
    entity.call(CHECK, None).await.unwrap_err();
    assert_eq!(entity.state, Some(state));
    assert_eq!((entity.writes, entity.signals.len()), (0, 0));
}

#[tokio::test]
async fn cleanup_rejects_unknown_version_without_promotion_async() {
    let mut state = old("3.0.0");
    state["data"]["conversationHistory"] = json!([{
        "$type": "request", "createdAt": text(at(0)), "messages": [
            {"role": "user", "contents": [{"$type": "uri", "uri": "https://example.test/media"}]},
        ],
    }]);
    refused(state).await;
}

#[tokio::test]
async fn cleanup_never_promotes_legacy_state_async() {
    for version in ["1.0.0", "1.1.0", "1.2.0"] {
        let mut state = old(version);
        state["data"]["conversationHistory"] = json!([{
            "$type": "request", "correlationId": "legacy", "createdAt": text(at(0)), "messages": [],
        }]);
        let mut entity = Entity::new(Some(state));
        entity.repair().await;
        assert_eq!((entity.writes, entity.signals.len()), (0, 0));
    }
}

#[tokio::test]
async fn invalid_state_or_serialization_failure_cannot_partially_clean_async() {
    let mut state = imported(false, at(-1));
    state["data"]["completionReceipts"] = json!({});
    refused(state).await;
}

//! Operations without the agent have the same limit for the state, and they never remove proofs to make place.

use std::sync::Arc;

use agent_framework_core::Clock;
use agent_framework_durable::retention::StateCapacityError;
use agent_framework_durable::{Retention, RetentionMode, StateBudget};
use agent_framework_testkit::{FakeClient, ManualClock};
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::host::{Host, chat};
use crate::migration::{digest, failed, source};
use crate::moved::{DESTINATION, proven_order};
use crate::service::codes;
use crate::state::empty;

const SMALL: u64 = 256;

/// A clock, its time, and a state with an answer that is over and one that is not.
struct Setup {
    clock: ManualClock,
    before: Value,
}

fn write(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::AutoSi, false)
}

impl Setup {
    fn new() -> Self {
        let clock = ManualClock::new();
        let now = DateTime::<Utc>::from(clock.wall());
        let mut before = empty("2.0.0");
        let data = &mut before["data"];
        for (name, end) in [
            ("expired", now - TimeDelta::days(1)),
            ("live", now + TimeDelta::minutes(1)),
        ] {
            let common = json!({
                "correlationId": name, "outcome": "succeeded",
                "completedAt": write(now - TimeDelta::days(2)), "resultExpiresAt": write(end),
            });
            let mut result = common.clone();
            let contents = json!([{"$type": "text", "text": name}]);
            result["response"] = json!({"messages": [{"role": "assistant", "contents": contents}]});
            let mut receipt = common;
            receipt["resultState"] = json!("available");
            receipt["opaqueReceipt"] = json!("雪".repeat(100));
            data["terminalResults"][name] = result;
            data["completionReceipts"][name] = receipt;
        }
        let contents = json!([{"$type": "text", "text": "retain on expiry"}]);
        data["conversationHistory"] = json!([{
            "$type": "request", "correlationId": "history-only",
            "messages": [{"role": "user", "contents": contents}],
        }]);
        data["session"] = json!({
            "session_id": "@dafx-review@thread", "state": {"opaque": [null, false, "雪"]},
        });
        Self { clock, before }
    }

    /// The state after the first answer went away.
    fn expired(&self) -> Value {
        let mut after = self.before.clone();
        let data = &mut after["data"];
        data["terminalResults"]
            .as_object_mut()
            .unwrap()
            .remove("expired");
        let receipt = &mut data["completionReceipts"]["expired"];
        receipt["resultState"] = json!("unavailable");
        receipt["resultUnavailableAt"] = json!(write(self.clock.wall().into()));
        after
    }

    fn host(&self, budget: StateBudget, state: &Value) -> (Host, FakeClient) {
        let client = FakeClient::new(Vec::<agent_framework_core::types::ChatResponse>::new());
        let rules = Retention::new()
            .with_mode(RetentionMode::FollowCompaction)
            .with_budget(budget);
        let agent = chat(&client)
            .with_retention(rules)
            .with_clock(Arc::new(self.clock.clone()));
        (Host::of(agent, "thread").with_state(state), client)
    }
}

fn size(state: &Value) -> u64 {
    state.to_string().len() as u64
}

fn budgets(after: &Value) -> [StateBudget; 3] {
    assert!(size(after) > SMALL);
    [
        StateBudget::Bytes(SMALL),
        StateBudget::Bytes(size(after)),
        StateBudget::Off,
    ]
}

/// The operation gives this state, or it changes nothing when the state is too large.
async fn check(setup: &Setup, operation: &str, after: &Value) {
    for budget in budgets(after) {
        let (mut host, client) = setup.host(budget, &setup.before);
        let result = host.call(operation, None).await;
        if budget == StateBudget::Bytes(SMALL) {
            let error = result.unwrap_err();
            let error = StateCapacityError::of(&error).unwrap();
            assert_eq!((error.size, error.floor), (size(after), size(after)));
            assert_eq!((error.budget, error.target), (SMALL, SMALL));
            assert_eq!((host.raw(), host.writes), (setup.before.clone(), 0));
        } else {
            result.unwrap();
            assert_eq!(host.raw(), *after);
            assert_eq!(host.writes, 1);
        }
        assert_eq!(client.calls(), 0);
    }
}

#[tokio::test]
async fn test_reset_retains_receipt_floor_and_rolls_back_on_capacity_failure() {
    let setup = Setup::new();
    let mut after = setup.expired();
    let data = after["data"].as_object_mut().unwrap();
    data.insert("conversationHistory".to_owned(), json!([]));
    data.remove("session");
    check(&setup, "reset", &after).await;
}

#[tokio::test]
async fn test_expiry_retains_receipt_floor_and_rolls_back_on_capacity_failure() {
    let setup = Setup::new();
    let after = setup.expired();
    check(&setup, "expire_responses", &after).await;
    let (mut host, _) = setup.host(StateBudget::Off, &setup.before);
    for count in [1, 0] {
        let result = host.call("expire_responses", None).await.unwrap();
        assert_eq!(result, Some(json!(count)));
    }
    assert_eq!(host.writes, 1);
}

/// Another answer whose time is over is no reason to write.
#[tokio::test]
async fn test_live_duplicate_returns_committed_result_without_maintenance() {
    let setup = Setup::new();
    for budget in budgets(&setup.expired()) {
        let (mut host, client) = setup.host(budget, &setup.before);
        for _ in 0..2 {
            assert_eq!(host.say("must not execute", "live").await.text(), "live");
        }
        assert_eq!((host.raw(), host.writes), (setup.before.clone(), 0));
        assert_eq!(client.calls(), 0);
    }
}

#[tokio::test]
async fn test_expired_duplicate_reports_unavailability_without_maintenance() {
    let setup = Setup::new();
    for before in [setup.before.clone(), setup.expired()] {
        for budget in budgets(&before) {
            let (mut host, client) = setup.host(budget, &before);
            for _ in 0..2 {
                let answer = host.say("must not execute", "expired").await;
                assert_eq!(codes(&answer), ["response_expired"]);
                let properties = json!({
                    "durable_status": "already_completed", "correlation_id": "expired",
                    "durable_outcome": "succeeded",
                });
                assert_eq!(json!(answer.additional_properties), properties);
            }
            assert_eq!((host.raw(), host.writes), (before.clone(), 0));
            assert_eq!(client.calls(), 0);
        }
    }
}

#[tokio::test]
async fn test_migrate_protects_fresh_results_and_binding_and_leaves_destination_empty() {
    let setup = Setup::new();
    let order = proven_order(&source(), &[failed("done")]);
    let new = |budget| {
        let (mut host, client) = setup.host(budget, &json!({}));
        host.saved = None;
        host.entity = DESTINATION.parse().unwrap();
        (host, client)
    };
    let (mut host, _) = new(StateBudget::Off);
    let result = host.call("migrate", Some(order.clone())).await.unwrap();
    let after = host.raw();
    let data = &after["data"];
    assert_eq!(
        data["completionReceipts"]["done"]["resultState"],
        "available"
    );
    assert_eq!(data["migration"]["requestDigest"], digest(&order));

    for budget in budgets(&after) {
        let (mut host, client) = new(budget);
        let taken = host.call("migrate", Some(order.clone())).await;
        if budget == StateBudget::Bytes(SMALL) {
            let error = taken.unwrap_err();
            let error = StateCapacityError::of(&error).unwrap();
            assert_eq!((error.size, error.floor), (size(&after), size(&after)));
            assert_eq!((&host.saved, host.writes), (&None, 0));
        } else {
            assert_eq!(taken.unwrap(), result);
            assert_eq!(host.raw(), after);
            assert_eq!(host.writes, 1);
        }
        assert_eq!(client.calls(), 0);
    }
}

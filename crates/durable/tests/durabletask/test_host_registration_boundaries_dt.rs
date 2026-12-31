//! Names on one worker, and the limits that reach an entity.

use agent_framework_durable::{DurableAgent, Retention, StateBudget, Tasks};
use agent_framework_testkit::{FakeClient, say};
use serde_json::Value;

use crate::host::{Host, Plain, chat};
use crate::retention::{old, turns};

const LIMIT: u64 = 20_000;

/// The size of the state after a turn. Before it, the conversation has about 27,000 bytes.
async fn size_after_turn(agent: DurableAgent) -> usize {
    let mut seed = agent_framework_durable::SessionState::new();
    turns(&mut seed, 12, 1_000, |_| old());
    let mut host = Host::new(agent).with_state(&Value::Object(seed.into_json()));
    host.say("question", "new").await;
    host.saved.unwrap().len()
}

fn agent() -> DurableAgent {
    chat(&FakeClient::new([say("answer")]))
}

#[test]
fn test_case_folded_agent_identity_is_checked_before_native_registration() {
    let mut tasks = Tasks::new();
    let named = |name: &str| Plain::say("x").named(name).durable();
    named("Assistant").register(&mut tasks).unwrap();
    named("assistant").register(&mut tasks).unwrap_err();
    // The scheduler has the names of entities in small letters.
    assert_eq!(tasks.names().entities, ["dafx-assistant"]);
}

#[tokio::test]
async fn test_dts_worker_resolves_backend_budget_on_every_surface() {
    let size = size_after_turn(agent().with_state_limit(LIMIT)).await;
    assert!(size < 20_000, "{size}");
}

#[tokio::test]
async fn test_explicit_budget_works_with_an_unknown_backend() {
    let rules = Retention::new().with_budget(StateBudget::Bytes(LIMIT));
    let agent = agent().with_state_limit(u64::MAX).with_retention(rules);
    let size = size_after_turn(agent).await;
    assert!(size < 20_000, "{size}");
}

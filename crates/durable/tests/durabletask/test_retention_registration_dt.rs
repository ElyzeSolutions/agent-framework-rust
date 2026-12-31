//! The limits of an agent, from its settings to its first turn.

use std::time::Duration;

use agent_framework_durable::{DurableAgent, Retention, RetentionMode, StateBudget, Tasks};
use agent_framework_testkit::{FakeClient, say};
use serde_json::Value;

use crate::host::{Host, chat};
use crate::retention::{old, turns};

const LIMIT: u64 = 20_000;

fn agent() -> DurableAgent {
    chat(&FakeClient::new([say("answer")])).with_state_limit(LIMIT)
}

/// How many messages of 24 old ones are left after a turn. All together they need about 27,000 bytes.
async fn left(agent: DurableAgent) -> usize {
    let mut seed = agent_framework_durable::SessionState::new();
    turns(&mut seed, 12, 1_000, |_| old());
    let mut host = Host::new(agent).with_state(&Value::Object(seed.into_json()));
    host.say("question", "new").await;
    host.state().message_count() - 2
}

#[tokio::test]
async fn test_worker_defaults_reach_the_entity_consumer() {
    // The conversation goes on: without room for a new turn it would be over.
    let left = left(agent()).await;
    assert!((1..24).contains(&left), "{left}");
}

#[tokio::test]
async fn test_host_budget_default_is_backend_aware() {
    assert_eq!(left(agent().with_state_limit(1_048_576)).await, 24);
    assert!(left(agent().with_state_limit(LIMIT)).await < 24);
}

#[tokio::test]
async fn test_worker_pressure_budget_is_independent_of_retention() {
    for mode in [RetentionMode::KeepAll, RetentionMode::FollowCompaction] {
        for (budget, is_full) in [
            (StateBudget::Off, true),
            (StateBudget::Bytes(LIMIT), false),
            (StateBudget::BackendLimit, false),
        ] {
            let rules = Retention::new()
                .with_mode(mode)
                .with_budget(budget)
                .with_watermarks(0.95, 0.8);
            let left = left(agent().with_retention(rules)).await;
            assert_eq!(left == 24, is_full, "{mode:?} {budget:?}");
        }
    }
}

#[tokio::test]
async fn test_budget_override_distinguishes_omitted_and_disabled() {
    assert!(left(agent()).await < 24);
    assert_eq!(left(agent().with_retention(Retention::new())).await, 24);
}

#[test]
fn test_invalid_settings_fail_before_registration() {
    let rules = Retention::new();
    let mut agents = vec![
        agent().with_retention(rules.with_budget(StateBudget::Bytes(0))),
        agent().with_delivery_window(Duration::ZERO),
        agent().with_time_to_live(Duration::ZERO),
    ];
    let marks = [
        (0.0, 0.7),
        (1.1, 0.7),
        (f64::NAN, 0.7),
        (f64::INFINITY, 0.7),
        (0.85, 0.0),
        (0.85, -0.1),
        (0.85, f64::NAN),
        (0.7, 0.7),
        (0.6, 0.7),
    ];
    agents
        .extend(marks.map(|(high, low)| agent().with_retention(rules.with_watermarks(high, low))));
    for agent in agents {
        let mut tasks = Tasks::new();
        let text = format!("{agent:?}");
        assert!(agent.register(&mut tasks).is_err(), "{text}");
        assert_eq!(tasks.names().entities.len(), 0);
    }
}

#[test]
fn test_backend_registration_failure_does_not_record_an_agent() {
    let mut tasks = Tasks::new();
    agent().register(&mut tasks).unwrap();
    agent().register(&mut tasks).unwrap_err();
    assert_eq!(tasks.names().entities.len(), 1);
}

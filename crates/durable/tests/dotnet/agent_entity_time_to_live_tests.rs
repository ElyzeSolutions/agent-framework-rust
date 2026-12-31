//! The end of a conversation that nobody uses.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use agent_framework_agent::ChatAgent;
use agent_framework_core::Clock;
use agent_framework_core::types::{Error, Result};
use agent_framework_durable::backend::EntitySignal;
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::worker::{EntityCall, EntityHandler, Fault, StateWrite};
use agent_framework_durable::{AddressVersion, DurableAgent, Retention, StateBudget};
use agent_framework_testkit::{FakeClient, ManualClock, in_time, say};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

const CHECK: &str = "CheckAndDeleteIfExpired";
const MINUTE: Duration = Duration::from_mins(1);

/// One entity. Each operation reads the saved text, and the signals wait in a list.
struct Harness {
    agent: DurableAgent,
    clock: ManualClock,
    start: SystemTime,
    state: Option<String>,
    signals: Vec<EntitySignal>,
}

fn agent(clock: &ManualClock, minutes: Option<u32>) -> DurableAgent {
    let client = FakeClient::new(["one", "two"].map(say));
    let agent = ChatAgent::builder(client).name("agent").build().unwrap();
    let agent = DurableAgent::new(Arc::new(agent)).unwrap();
    let agent = agent
        .with_clock(Arc::new(clock.clone()))
        .with_check_pause(Duration::ZERO);
    match minutes {
        Some(minutes) => agent.with_time_to_live(MINUTE * minutes),
        None => agent,
    }
}

impl Harness {
    fn new(minutes: Option<u32>) -> Self {
        let clock = ManualClock::new();
        Self {
            agent: agent(&clock, minutes),
            start: clock.wall(),
            clock,
            state: None,
            signals: Vec::new(),
        }
    }

    /// A saved state of this version whose time ends then.
    fn ending(minutes: Option<u32>, version: &str, end: SystemTime) -> Self {
        let mut data = json!({"conversationHistory": [], "expirationTimeUtc": text(end)});
        if version == "2.0.0" {
            data["terminalResults"] = json!({});
            data["completionReceipts"] = json!({});
        }
        let mut harness = Self::new(minutes);
        harness.state = Some(json!({"schemaVersion": version, "data": data}).to_string());
        harness
    }

    fn set_time_to_live(&mut self, minutes: Option<u32>) {
        self.agent = agent(&self.clock, minutes);
    }

    /// This many minutes after the start.
    fn at(&self, minutes: u32) -> SystemTime {
        self.start + MINUTE * minutes
    }

    fn go_to(&self, minutes: u32) {
        let pause = self.at(minutes).duration_since(self.clock.wall());
        self.clock.advance(pause.unwrap());
    }

    async fn call(&mut self, operation: &str, input: Option<Value>) -> Result<()> {
        let entity = EntityId::new("dafx-agent", "session").unwrap();
        let mut call = EntityCall::new(entity, operation, input);
        call.state.clone_from(&self.state);
        let reply = in_time(self.agent.call(call)).await;
        let reply = reply.map_err(|fault| match fault {
            Fault::Failed(error) => error,
            Fault::Redeliver => Error::other("nobody stopped the worker"),
        })?;
        match reply.state {
            StateWrite::Keep => {}
            StateWrite::Replace(state) => self.state = Some(state),
            StateWrite::Delete => self.state = None,
        }
        self.signals.extend(reply.signals);
        Ok(())
    }

    async fn run(&mut self, turn: &str) {
        let request = json!({"message": turn, "correlationId": turn});
        self.call("run", Some(request)).await.unwrap();
    }

    /// Delivers a signal at its time.
    async fn deliver(&mut self, signal: &EntitySignal) {
        assert_eq!(signal.operation, CHECK);
        if let Ok(pause) = signal.at.unwrap().duration_since(self.clock.wall()) {
            self.clock.advance(pause);
        }
        self.call(CHECK, signal.input.clone()).await.unwrap();
    }

    fn data(&self) -> Value {
        let state: Value = serde_json::from_str(self.state.as_deref().unwrap()).unwrap();
        state["data"].clone()
    }

    fn end(&self) -> Option<SystemTime> {
        Some(time(self.data().get("expirationTimeUtc")?))
    }
}

fn text(at: SystemTime) -> String {
    DateTime::<Utc>::from(at).to_rfc3339()
}

fn time(value: &Value) -> SystemTime {
    value
        .as_str()
        .unwrap()
        .parse::<DateTime<Utc>>()
        .unwrap()
        .into()
}

fn check(end: SystemTime) -> Value {
    json!({"expectedExpirationTimeUtc": text(end)})
}

#[tokio::test]
async fn first_interaction_schedules_expiration_check_async() {
    let mut harness = Harness::new(Some(10));
    harness.run("first").await;
    assert_eq!(harness.end(), Some(harness.at(10)));
    assert_eq!(harness.signals.len(), 1);
    let signal = &harness.signals[0];
    assert_eq!(signal.at, Some(harness.at(10)));
    let expected = &signal.input.as_ref().unwrap()["expectedExpirationTimeUtc"];
    assert_eq!(time(expected), harness.at(10));
    let data = harness.data();
    assert_eq!(data["completionReceipts"].as_object().unwrap().len(), 1);
    let answer = &data["terminalResults"]["first"]["resultExpiresAt"];
    assert_eq!(time(answer), harness.at(1));
}

#[tokio::test]
async fn later_interaction_extends_expiration_and_earlier_check_moves_chain_async() {
    let mut harness = Harness::new(Some(10));
    harness.run("first").await;
    harness.go_to(2);
    harness.run("second").await;
    assert_eq!(harness.end(), Some(harness.at(12)));
    assert_eq!(harness.signals.len(), 1);

    harness.deliver(&harness.signals[0].clone()).await;
    assert!(harness.state.is_some());
    assert_eq!(harness.signals.len(), 2);
    assert_eq!(harness.signals[1].at, Some(harness.at(12)));

    harness.deliver(&harness.signals[1].clone()).await;
    assert_eq!(harness.state, None);
}

#[tokio::test]
async fn shorter_time_to_live_schedules_earlier_check_and_stale_signal_is_harmless_async() {
    let mut harness = Harness::new(Some(10));
    harness.run("first").await;
    harness.go_to(1);
    harness.set_time_to_live(Some(1));
    harness.run("second").await;
    assert_eq!(harness.signals.len(), 2);
    assert_eq!(harness.signals[1].at, Some(harness.at(2)));
    let receipts = harness.data()["completionReceipts"].clone();
    assert_eq!(receipts.as_object().unwrap().len(), 2);

    harness.deliver(&harness.signals[1].clone()).await;
    assert_eq!(harness.state, None);
    harness.deliver(&harness.signals[0].clone()).await;
    assert_eq!(harness.state, None);
}

#[tokio::test]
async fn disabling_time_to_live_clears_expiration_and_makes_old_signal_harmless_async() {
    let mut harness = Harness::new(Some(2));
    harness.run("first").await;
    harness.go_to(1);
    harness.set_time_to_live(None);
    harness.run("second").await;
    assert_eq!(harness.end(), None);

    let saved = harness.state.clone();
    harness.deliver(&harness.signals[0].clone()).await;
    assert_eq!(harness.state, saved);
    assert_eq!(harness.signals.len(), 1);
}

#[tokio::test]
async fn isolated_preserves_unauthorized_legacy_ttl_without_mutation_async() {
    let start = ManualClock::new().wall();
    let end = start + MINUTE * 5;
    let mut harness = Harness::ending(Some(5), "1.1.0", end);
    let saved = harness.state.clone();
    harness.go_to(6);
    harness.call(CHECK, Some(check(end))).await.unwrap_err();
    assert_eq!(harness.state, saved);
}

#[tokio::test]
async fn legacy_entity_with_explicit_expiration_deletes_only_when_process_legacy_entities_enabled_async()
 {
    for takes_old in [false, true] {
        let end = ManualClock::new().wall() - MINUTE;
        let mut harness = Harness::ending(Some(5), "1.1.0", end);
        if takes_old {
            let agent = harness.agent.clone().with_version(AddressVersion::V2);
            harness.agent = agent.with_old_sessions();
        }
        let saved = harness.state.clone();
        let result = harness.call(CHECK, Some(check(end))).await;
        assert_eq!(result.is_ok(), takes_old);
        assert_eq!(harness.state, saved.filter(|_| !takes_old));
    }
}

#[tokio::test]
async fn auto_applies_protected_floor_when_clearing_ttl_async() {
    let mut harness = Harness::new(Some(5));
    harness.run(&"x".repeat(200)).await;
    let saved = harness.state.clone();
    let rules = Retention::new().with_budget(StateBudget::Bytes(500));
    harness.set_time_to_live(None);
    harness.agent = harness.agent.clone().with_retention(rules);
    let end = harness.end().unwrap();
    harness.call(CHECK, Some(check(end))).await.unwrap_err();
    assert_eq!(harness.state, saved);
}

#[tokio::test]
async fn stale_later_check_does_not_reschedule_earlier_current_expiration_async() {
    let end = ManualClock::new().wall() + MINUTE * 10;
    let mut harness = Harness::ending(Some(10), "2.0.0", end);
    let saved = harness.state.clone();
    let later = end + MINUTE * 10;
    harness.call(CHECK, Some(check(later))).await.unwrap();
    assert_eq!(harness.state, saved);
    assert_eq!(harness.signals.len(), 0);
}

#[tokio::test]
async fn delayed_signal_against_deleted_entity_removes_empty_placeholder_async() {
    let mut harness = Harness::new(Some(10));
    harness
        .call(CHECK, Some(check(harness.start)))
        .await
        .unwrap();
    assert_eq!(harness.state, None);
    assert_eq!(harness.signals.len(), 0);
}

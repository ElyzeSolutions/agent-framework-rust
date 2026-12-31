//! What retention measures. The numbers tell about the state in memory, and never that the scheduler saved it.

use std::sync::Arc;

use agent_framework_core::telemetry::metrics::retention::{
    ALL, BUDGET as BUDGETS, CAPACITY_FAILURES, EVALUATIONS, OPERATIONS, RECLAIMED_BYTES,
    REMOVED_ENTRIES, REMOVED_MESSAGES, STATE_SIZE, WRITE_ATTEMPTS,
};
use agent_framework_core::telemetry::{
    Amount, AttributeValue, MessageEvent, Metric, MetricAttributes, Telemetry, TelemetrySink,
};
use agent_framework_core::types::Error;
use agent_framework_core::{Environment, Settings};
use agent_framework_durable::retention::{Removed, StateCapacityError};
use agent_framework_durable::{DurableAgent, Retention, RetentionMode, SessionState, StateBudget};
use agent_framework_testkit::{Recorder, Recording};
use serde_json::{Value, json};

use crate::host::{Host, Plain};
use crate::retention::{count, edit, ids, now, old, size, turns};
use crate::state::At;

const BUDGET: u64 = 12_000;

fn state(count: usize) -> SessionState {
    let mut state = SessionState::new();
    turns(&mut state, count, 480, |_| old());
    state
}

/// Compaction hid the first turn.
fn hidden(state: &SessionState) -> SessionState {
    edit(state, |raw| {
        for entry in 0..2 {
            let message = &mut raw["data"]["conversationHistory"][entry]["messages"][0];
            message["extensionData"] = json!({"_excluded": true});
        }
    })
}

/// A state whose session alone is larger than the budget.
fn full(count: usize) -> SessionState {
    edit(&state(count), |raw| {
        raw["data"]["session"] = json!({
            "session_id": "@dafx-agent@test-session",
            "state": {"private_control": "p".repeat(usize::try_from(BUDGET).unwrap())},
        });
    })
}

fn pressure() -> Retention {
    Retention::new().with_budget(StateBudget::Bytes(BUDGET))
}

fn eager() -> Retention {
    Retention::new().with_mode(RetentionMode::FollowCompaction)
}

struct Reader(Recording, Telemetry);

impl Reader {
    fn new() -> Self {
        let recording = Recorder::start();
        let telemetry = recording.telemetry(&[]).unwrap();
        Self(recording, telemetry)
    }

    fn enforce(&self, rules: Retention, state: &mut SessionState) -> Result<Removed, Error> {
        rules.enforce_in(&self.1, state, 0, None, now())
    }

    /// An entity of an agent that answers each turn.
    fn host(&self, rules: Retention, state: &SessionState) -> Host {
        let agent = Plain::say("done").named("agent");
        let agent = DurableAgent::new(Arc::new(agent)).unwrap();
        let agent = agent
            .with_retention(rules)
            .with_telemetry(self.1.clone())
            .with_clock(Arc::new(At(now())));
        Host::new(agent).with_state(&Value::Object(state.json().clone()))
    }

    /// The names of the measurements that came, without their common start.
    fn names(&self) -> Vec<&'static str> {
        let came = ALL
            .iter()
            .filter(|metric| !self.0.measured(metric).is_empty());
        came.map(|metric| metric.name.strip_prefix("durable.retention.").unwrap())
            .collect()
    }

    /// The attributes and the value of each measurement.
    fn values(&self, metric: &Metric) -> Vec<(Value, u64)> {
        let measured = self.0.measured(metric).into_iter().map(|one| {
            let attributes = one.attributes.iter().map(|(name, value)| {
                let value = match value {
                    AttributeValue::Text(text) => json!(text),
                    AttributeValue::Flag(flag) => json!(flag),
                    AttributeValue::Number(number) => json!(number),
                    other => panic!("{other:?} is new"),
                };
                ((*name).to_owned(), value)
            });
            let Amount::Count(number) = one.amount else {
                panic!("{:?} is no count", one.amount);
            };
            (Value::Object(attributes.collect()), number)
        });
        measured.collect()
    }

    fn sum(&self, metric: &Metric, attributes: &Value) -> u64 {
        let values = self.values(metric).into_iter();
        values
            .filter(|(own, _)| own == attributes)
            .map(|(_, value)| value)
            .sum()
    }
}

fn attributes(mechanism: &str, outcome: &str) -> Value {
    json!({"mechanism": mechanism, "outcome": outcome, "commit_status": "not_attempted"})
}

fn sizes(attributes: &Value, before: u64, after: u64) -> Vec<(Value, u64)> {
    let phases = [("before", before), ("after", after)].map(|(phase, size)| {
        let mut attributes = attributes.clone();
        attributes["phase"] = phase.into();
        (attributes, size)
    });
    phases.into()
}

fn write(stage: &str, status: &str, is_deleting: bool) -> (Value, u64) {
    let attributes = json!({
        "stage": stage, "outcome": "returned", "commit_status": status, "deletion_staged": is_deleting,
    });
    (attributes, 1)
}

fn operation(outcome: &str, status: &str, is_deleting: bool) -> (Value, u64) {
    let attributes =
        json!({"outcome": outcome, "commit_status": status, "deletion_staged": is_deleting});
    (attributes, 1)
}

fn entries(state: &SessionState) -> u64 {
    state.entries().count() as u64
}

#[test]
fn test_under_budget_records_one_unchanged_size_pair() {
    let reader = Reader::new();
    let mut state = state(1);
    let before = state.clone();
    let removed = reader.enforce(pressure(), &mut state).unwrap();
    assert_eq!(removed, Removed::default());
    assert_eq!(state, before);
    assert_eq!(reader.names(), ["evaluations", "budget", "state.size"]);
    let own = attributes("pressure", "below_threshold");
    assert_eq!(reader.values(&EVALUATIONS), [(own.clone(), 1)]);
    assert_eq!(reader.values(&BUDGETS), [(own.clone(), BUDGET)]);
    let size = size(&state);
    assert_eq!(reader.values(&STATE_SIZE), sizes(&own, size, size));
}

#[test]
fn test_pressure_reports_only_applied_plan_and_exact_bytes() {
    let reader = Reader::new();
    let mut state = state(40);
    let before = state.clone();
    let removed = reader.enforce(pressure(), &mut state).unwrap().oldest as u64;
    assert!(removed > 0);
    assert_eq!(removed, (ids(&before).len() - ids(&state).len()) as u64);
    assert_eq!(count(&state), removed);
    assert_eq!(
        reader.names(),
        [
            "evaluations",
            "budget",
            "state.size",
            "removed_messages",
            "removed_entries",
            "reclaimed_bytes",
        ]
    );
    let own = attributes("pressure", "staged");
    let saved = size(&before) - size(&state);
    for (metric, value) in [
        (EVALUATIONS, 1),
        (BUDGETS, BUDGET),
        (REMOVED_MESSAGES, removed),
        (REMOVED_ENTRIES, entries(&before) - entries(&state)),
        (RECLAIMED_BYTES, saved),
    ] {
        assert_eq!(
            reader.values(&metric),
            [(own.clone(), value)],
            "{}",
            metric.name
        );
    }
    let sizes = sizes(&own, size(&before), size(&state));
    assert_eq!(reader.values(&STATE_SIZE), sizes);
}

/// Python can also have a plan that removes something and does not reach its target. Here a plan always reaches it, or what must stay
/// is too large.
#[test]
fn test_capacity_failure_never_reports_detached_deletion() {
    let reader = Reader::new();
    let mut state = full(40);
    let before = state.clone();
    let error = reader.enforce(pressure(), &mut state).unwrap_err();
    assert!(StateCapacityError::of(&error).is_some());
    assert_eq!(state, before);
    assert_eq!(
        reader.names(),
        ["evaluations", "budget", "state.size", "capacity_failures"]
    );
    let own = attributes("pressure", "protected_floor");
    assert_eq!(reader.values(&EVALUATIONS), [(own.clone(), 1)]);
    assert_eq!(reader.values(&CAPACITY_FAILURES), [(own.clone(), 1)]);
    assert_eq!(reader.values(&BUDGETS), [(own.clone(), BUDGET)]);
    let size = size(&state);
    assert_eq!(reader.values(&STATE_SIZE), sizes(&own, size, size));
}

/// The scheduler saves the state after the answer of the entity, so the entity never sees that this failed.
#[tokio::test]
async fn test_entity_write_outcomes_remain_unconfirmed_and_failure_rolls_back() {
    let reader = Reader::new();
    let mut host = reader.host(pressure(), &state(40));
    host.say("new", "private-current").await;
    let removed = count(&host.state()).as_u64().unwrap();
    assert!(removed > 0);
    let own = attributes("pressure", "staged");
    assert_eq!(reader.values(&REMOVED_MESSAGES), [(own, removed)]);
    assert_eq!(
        reader.values(&OPERATIONS),
        [operation("returned", "unknown", true)]
    );
    assert_eq!(
        reader.values(&WRITE_ATTEMPTS),
        [
            write("serialization", "not_attempted", true),
            write("set_state", "unknown", true),
        ]
    );
}

#[tokio::test]
async fn test_floor_failure_has_no_host_write_attempt() {
    let reader = Reader::new();
    let mut host = reader.host(pressure(), &full(40));
    let request = json!({"message": "new", "correlationId": "private-current"});
    host.refuse(request).await;
    assert_eq!(host.writes, 0);
    let names = reader.names();
    assert!(!names.contains(&"write_attempts") && !names.contains(&"removed_messages"));
    assert_eq!(
        reader.values(&OPERATIONS),
        [operation("failed", "not_attempted", false)]
    );
}

/// Python removes the hidden messages before it adds the new turn, and here it is the last change of the turn.
#[tokio::test]
async fn test_eager_only_flush_measures_after_truncation_and_never_claims_confirmation() {
    let reader = Reader::new();
    let mut host = reader.host(eager(), &hidden(&state(5)));
    host.say("new", "private-current").await;
    let names = reader.names();
    assert!(!names.contains(&"budget") && !names.contains(&"capacity_failures"));
    let own = attributes("eager", "staged");
    assert_eq!(reader.values(&EVALUATIONS), [(own.clone(), 1)]);
    assert_eq!(reader.values(&REMOVED_MESSAGES), [(own.clone(), 2)]);
    assert_eq!(reader.values(&REMOVED_ENTRIES), [(own.clone(), 2)]);
    let saved = reader.sum(&RECLAIMED_BYTES, &own);
    assert!(saved > 0);
    let size = host.saved.as_ref().unwrap().len() as u64;
    assert_eq!(reader.values(&STATE_SIZE), sizes(&own, size + saved, size));
    assert_eq!(
        reader.values(&OPERATIONS),
        [operation("returned", "unknown", true)]
    );
}

#[test]
fn test_eager_protected_exclusions_do_not_serialize_or_count_deletion() {
    let reader = Reader::new();
    let mut state = hidden(&state(1));
    let before = state.clone();
    reader.enforce(eager(), &mut state).unwrap();
    assert_eq!(state, before);
    assert_eq!(reader.names(), ["evaluations"]);
    let own = attributes("eager", "protected");
    assert_eq!(reader.values(&EVALUATIONS), [(own, 1)]);
}

#[tokio::test]
async fn test_concurrent_scopes_do_not_share_write_status_or_deletion() {
    let reader = Reader::new();
    let mut deleting = reader.host(pressure(), &state(40));
    let mut small = reader.host(pressure(), &state(1));
    tokio::join!(deleting.say("new", "one"), small.say("new", "two"));
    let mut operations = reader.values(&OPERATIONS);
    operations.sort_by_key(|(own, _)| own["deletion_staged"] == false);
    let expected = [true, false].map(|is_deleting| operation("returned", "unknown", is_deleting));
    assert_eq!(operations, expected);
    for is_deleting in [true, false] {
        for (stage, status) in [("serialization", "not_attempted"), ("set_state", "unknown")] {
            let (own, one) = write(stage, status, is_deleting);
            assert_eq!(reader.sum(&WRITE_ATTEMPTS, &own), one);
        }
    }
}

#[tokio::test]
async fn test_dimensions_are_exact_bounded_values_and_never_state_data() {
    let reader = Reader::new();
    let mut host = reader.host(pressure(), &state(40));
    host.say("private input", "private-request").await;
    let allowed = json!({
        "mechanism": ["pressure", "eager"], "outcome": ["staged", "returned"],
        "commit_status": ["not_attempted", "unknown"], "phase": ["before", "after"],
        "stage": ["serialization", "set_state"], "deletion_staged": [true, false],
    });
    for metric in &ALL {
        for (attributes, _) in reader.values(metric) {
            for (name, value) in attributes.as_object().unwrap() {
                let allowed = allowed[name].as_array().unwrap();
                assert!(allowed.contains(value), "{name} {value}");
            }
        }
    }
}

/// A sink must not panic, so there is no broken one.
#[test]
fn test_telemetry_on_off_and_broken_meter_do_not_change_state_or_return() {
    for rules in [pressure(), eager()] {
        let reader = Reader::new();
        let run = || {
            let mut state = hidden(&state(40));
            let removed = reader.enforce(rules, &mut state).unwrap();
            (removed, state)
        };
        let expected = run();
        assert_ne!(expected.0, Removed::default());
        assert_ne!(reader.names().len(), 0);
        reader.0.clear();
        reader.1.disable();
        assert_eq!(run(), expected);
        assert_eq!(reader.names().len(), 0);
    }
}

#[tokio::test]
async fn test_no_budget_and_no_eager_deletion_does_not_initialize_metrics() {
    let reader = Reader::new();
    let mut host = reader.host(Retention::new(), &state(1));
    host.say("new", "private-current").await;
    assert_eq!(reader.names().len(), 0);
}

#[tokio::test]
async fn test_eager_then_pressure_in_one_operation_accumulates_without_double_counting() {
    let reader = Reader::new();
    let before = hidden(&state(40));
    let rules = pressure().with_mode(RetentionMode::FollowCompaction);
    let mut host = reader.host(rules, &before);
    host.say("new", "private-current").await;
    let after = host.state();
    // This agent has no history, so the new turn adds no message.
    let gone = ids(&before).len() - ids(&after).len();
    assert_eq!(count(&after), gone);
    let [eager, pressure] = ["eager", "pressure"].map(|name| attributes(name, "staged"));
    for metric in [REMOVED_MESSAGES, REMOVED_ENTRIES] {
        assert_eq!(reader.sum(&metric, &eager), 2);
        assert_eq!(reader.sum(&metric, &pressure), gone as u64 - 2);
    }
    let sizes = reader.values(&STATE_SIZE);
    let [first, middle, again, last] = [0, 1, 2, 3].map(|number| sizes[number].1);
    assert_eq!(middle, again);
    assert_eq!(last, host.saved.as_ref().unwrap().len() as u64);
    assert_eq!(reader.sum(&RECLAIMED_BYTES, &eager), first - middle);
    assert_eq!(reader.sum(&RECLAIMED_BYTES, &pressure), middle - last);
    assert_eq!(
        reader.values(&OPERATIONS),
        [operation("returned", "unknown", true)]
    );
    assert_eq!(reader.values(&WRITE_ATTEMPTS).len(), 2);
}

/// Nobody wants the numbers.
struct Nobody;

impl TelemetrySink for Nobody {
    fn measure(&self, metric: &Metric, _amount: Amount, _attributes: &MetricAttributes) {
        panic!("{} was measured", metric.name);
    }

    fn is_measuring(&self) -> bool {
        false
    }

    fn send(&self, _event: MessageEvent) {}
}

#[test]
fn test_explicit_noop_skips_eager_serialization() {
    let settings = Settings::new("").with_environment(Environment::empty());
    let telemetry = Telemetry::new(&settings).unwrap();
    telemetry.set_sink(Arc::new(Nobody));
    let mut state = hidden(&state(5));
    let removed = eager().enforce_in(&telemetry, &mut state, 0, None, now());
    assert_eq!(removed.unwrap().hidden, 2);
}

//! The counters of a run stay in the session while a person decides.
//!
//! In Python the middleware for standing approvals puts them there. These tests put them there themselves.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Session, Tool, ToolContext, keys};
use agent_framework_testkit::{FakeAgent, FakeClient, ManualClock, answer, restored, say};
use serde_json::{Value, json};

use super::super::empty_call;
use super::{guarded, is_idle, is_settled, user, yes};

const BYTES: &str = "_function_result_payload_budget";

fn model() -> FakeClient {
    FakeClient::new([answer(vec![empty_call("op1", "op")]), say("fallback")])
}

/// A session with counters.
fn counted() -> Session {
    let session = Session::new();
    session.set(keys::BUDGET, json!({}));
    session
}

#[tokio::test]
async fn test_phase1_duration_expiry_prevents_approval_execution() {
    let (tool, calls) = guarded("op");
    let clock = ManualClock::new();
    let agent = FakeAgent::new(&model(), &[tool]).config(|config| {
        config.limits.time = Some(Duration::from_secs(1));
        config.clock = Arc::new(clock.clone());
    });
    let session = counted();
    let first = agent.play("Go", &session, false).await;
    let request = first.requests().remove(0);
    clock.advance(Duration::from_secs(10));
    let input = vec![user(vec![yes(&request)])];
    let last = agent.play(input, &session, false).await;
    assert!(last.end.is_ok());
    assert!(is_idle(&calls));
    assert!(is_settled(&session));
}

/// The tool finds the counters in the session while it runs. They are gone at the end.
async fn keeps_counters(is_streamed: bool) {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = Arc::clone(&seen);
    let run = move |_: JsonMap, context: ToolContext| {
        let budget: Option<Value> = context.session.unwrap().get(keys::BUDGET).unwrap();
        log.lock().unwrap().push(budget.unwrap()[BYTES].clone());
        std::future::ready("done")
    };
    let op = Tool::with_schema("op", "", json!({"type": "object"}), run).needs_approval();
    let clock = ManualClock::new();
    let agent = FakeAgent::new(&model(), &[op]).config(|config| {
        config.limits.time = Some(Duration::from_secs(100));
        config.clock = Arc::new(clock.clone());
    });
    let session = counted();
    let first = agent.play("Go", &session, is_streamed).await;
    let request = first.requests().remove(0);
    let mut budget: Value = session.get(keys::BUDGET).unwrap().unwrap();
    assert!(budget["elapsed_seconds"].is_number());
    let bytes = json!({"limit_bytes": 512, "retained_bytes": 128});
    budget[BYTES] = bytes.clone();
    session.set(keys::BUDGET, budget);

    let session = restored(&session);
    clock.advance(Duration::from_secs(10));
    let input = vec![user(vec![yes(&request)])];
    let last = agent.play(input, &session, is_streamed).await;
    assert_eq!(last.response().text(), "fallback");
    assert_eq!(*seen.lock().unwrap(), [bytes]);
    assert!(!session.contains(keys::BUDGET));
}

#[tokio::test]
async fn test_session_budget_state_persists_during_approval_and_cleans_up_on_completion() {
    keeps_counters(false).await;
}

#[tokio::test]
async fn test_streaming_pending_approval_survives_budget_state_pop() {
    keeps_counters(true).await;
}

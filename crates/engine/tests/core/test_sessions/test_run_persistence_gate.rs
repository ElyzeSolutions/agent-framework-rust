//! Python finds the gate through the running task, and gives runs an identity so that an agent inside of a tool does not use the gate of
//! its caller. Here a run has a gate only when somebody gives it one.

use std::sync::{Arc, Mutex};

use agent_framework_core::Session;
use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_engine::SaveGate;
use agent_framework_testkit::{FakeClient, TestAgent, saved_history, say};

/// No save.
const NONE: [&str; 0] = [];

/// Notes the order of the saves.
#[derive(Clone, Default)]
struct Saves(Arc<Mutex<Vec<&'static str>>>);

impl Saves {
    fn save(&self, name: &'static str) -> impl Future<Output = Result<()>> + use<> {
        let names = Arc::clone(&self.0);
        async move {
            names.lock().unwrap().push(name);
            Ok(())
        }
    }

    fn done(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn test_gate_defers_and_flush_runs_in_order() {
    let (saves, gate) = (Saves::default(), SaveGate::new());
    let mut held = gate.hold().unwrap();
    gate.save(saves.save("a")).await.unwrap();
    gate.save(saves.save("b")).await.unwrap();
    assert_eq!(saves.done(), NONE);
    held.release().await.unwrap();
    assert_eq!(saves.done(), ["a", "b"]);
    gate.save(saves.save("c")).await.unwrap();
    assert_eq!(saves.done(), ["a", "b", "c"]);
}

#[test]
fn test_reentering_an_active_gate_raises() {
    let gate = SaveGate::new();
    let held = gate.hold().unwrap();
    let error = gate.hold().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Middleware);
    assert!(error.to_string().contains("not re-entrant"));
    drop(held);
    assert!(gate.hold().is_ok());
}

#[tokio::test]
async fn test_gate_can_be_reused_sequentially() {
    let (saves, gate) = (Saves::default(), SaveGate::new());
    for name in ["first", "second"] {
        let mut held = gate.hold().unwrap();
        gate.save(saves.save(name)).await.unwrap();
        held.release().await.unwrap();
    }
    assert_eq!(saves.done(), ["first", "second"]);
}

#[tokio::test]
async fn test_drop_discards_deferred_persistence() {
    let (saves, gate) = (Saves::default(), SaveGate::new());
    let held = gate.hold().unwrap();
    gate.save(saves.save("denied")).await.unwrap();
    drop(held);
    gate.hold().unwrap().release().await.unwrap();
    assert_eq!(saves.done(), NONE);
}

#[tokio::test]
async fn test_nested_gates_collect_independently() {
    let saves = Saves::default();
    let (outer, inner) = (SaveGate::new(), SaveGate::new());
    let mut outer_held = outer.hold().unwrap();
    outer.save(saves.save("outer-1")).await.unwrap();
    let mut inner_held = inner.hold().unwrap();
    inner.save(saves.save("inner")).await.unwrap();
    outer.save(saves.save("outer-2")).await.unwrap();
    inner_held.release().await.unwrap();
    assert_eq!(saves.done(), ["inner"]);
    outer_held.release().await.unwrap();
    assert_eq!(saves.done(), ["inner", "outer-1", "outer-2"]);
}

/// A save behind the gate can save again when it runs. It does not wait for itself.
#[tokio::test]
async fn test_reentrant_persist_during_flush_runs_inline() {
    let (saves, gate) = (Saves::default(), SaveGate::new());
    let mut held = gate.hold().unwrap();
    let (again, inner) = (gate.clone(), saves.save("ran"));
    gate.save(async move { again.save(inner).await })
        .await
        .unwrap();
    held.release().await.unwrap();
    assert_eq!(saves.done(), ["ran"]);
}

#[tokio::test]
async fn test_flush_runs_callables_with_the_gate_context_suspended() {
    let saves = Saves::default();
    let (outer, inner) = (SaveGate::new(), SaveGate::new());
    let mut inner_held = inner.hold().unwrap();
    let (again, save) = (inner.clone(), saves.save("ran-inline"));
    inner
        .save(async move { again.save(save).await })
        .await
        .unwrap();
    let mut outer_held = outer.hold().unwrap();
    inner_held.release().await.unwrap();
    assert_eq!(saves.done(), ["ran-inline"]);
    outer_held.release().await.unwrap();
    assert_eq!(saves.done(), ["ran-inline"]);
}

/// An agent with this gate, whose tool runs another agent with another session.
async fn run_with_nested(gate: &SaveGate, is_streamed: bool) -> (Session, Session) {
    let nested = Session::new();
    let inner = TestAgent::with_history(&FakeClient::new([say("nested")]), &[]);
    let session = nested.clone();
    let schema = serde_json::json!({"type": "object"});
    let tool = agent_framework_core::Tool::with_schema(
        "ask",
        "",
        schema,
        move |_: agent_framework_core::types::JsonMap, _| {
            let (inner, session) = (inner.clone(), session.clone());
            async move {
                let played = inner.run(&session, ["question"], false).await;
                played.response().text()
            }
        },
    );
    let calls = crate::test_function_invocation_recovery::calls("1", "ask");
    let client = FakeClient::new([calls, say("own")]);
    let mut agent = TestAgent::with_history(&client, &[tool]);
    agent.gate = Some(gate.clone());
    let own = Session::new();
    let played = agent.run(&own, ["go"], is_streamed).await;
    assert_eq!(played.response().text(), "own");
    (own, nested)
}

#[tokio::test]
async fn test_suspension_makes_nested_persistence_inline() {
    let gate = SaveGate::new();
    let mut held = gate.hold().unwrap();
    let (own, nested) = run_with_nested(&gate, false).await;
    assert_eq!(
        saved_history(&nested).len(),
        2,
        "the inner agent saves at once"
    );
    assert_eq!(saved_history(&own).len(), 0);
    held.release().await.unwrap();
    assert_eq!(saved_history(&own).len(), 4);
}

#[tokio::test]
async fn test_bound_gate_defers_only_its_owner_run() {
    let gate = SaveGate::new();
    let held = gate.hold().unwrap();
    // A run beside it, with another agent and no gate.
    let sibling = TestAgent::with_history(&FakeClient::new([say("hello")]), &[]);
    let other = Session::new();
    sibling.run(&other, ["hi"], true).await.end.unwrap();
    let (own, _) = run_with_nested(&gate, true).await;
    assert_eq!(saved_history(&other).len(), 2);
    drop(held);
    assert_eq!(saved_history(&own).len(), 0, "nobody allowed the output");
}

/// A program with a loop of its own uses the gate directly. Only what it gives to the gate waits.
#[tokio::test]
async fn test_unbound_gate_defers_only_identity_less_persists() {
    let (saves, gate) = (Saves::default(), SaveGate::new());
    let mut held = gate.hold().unwrap();
    gate.save(saves.save("custom-own")).await.unwrap();
    let (_, nested) = run_with_nested(&SaveGate::new(), false).await;
    assert_eq!(saved_history(&nested).len(), 2);
    assert_eq!(saves.done(), NONE);
    held.release().await.unwrap();
    assert_eq!(saves.done(), ["custom-own"]);
}

/// A middleware that starts the run a second time holds the saves of both tries.
#[tokio::test]
async fn test_bind_owner_accepts_every_adopted_identity() {
    let gate = SaveGate::new();
    let held = gate.hold().unwrap();
    let mut agent = TestAgent::with_history(&FakeClient::new([say("one"), say("two")]), &[]);
    agent.gate = Some(gate.clone());
    let session = Session::new();
    for _ in 0..2 {
        agent.run(&session, ["go"], false).await.end.unwrap();
    }
    assert_eq!(saved_history(&session).len(), 0);
    drop(held);
    assert_eq!(saved_history(&session).len(), 0);
}

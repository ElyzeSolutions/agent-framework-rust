//! The option that removes answers at the end of their time.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_durable::DurableAgent;
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::worker::{EntityCall, EntityHandler, StateWrite};
use agent_framework_testkit::{FakeClient, in_time, say};
use serde_json::{Value, json};

/// Runs one turn. Gives the new state and the number of signals.
async fn turn(is_on: bool, id: &str, state: Option<String>) -> (String, usize) {
    let agent = ChatAgent::builder(FakeClient::new([say("done")])).name("agent");
    let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
    let agent = agent.with_result_cleanup(is_on);
    let entity = EntityId::new("dafx-agent", "session").unwrap();
    let request = json!({"message": "go", "correlationId": id});
    let mut call = EntityCall::new(entity, "run", Some(request));
    call.state = state;
    let reply = in_time(agent.call(call)).await.unwrap();
    let StateWrite::Replace(state) = reply.state else {
        panic!("the turn must write its state");
    };
    (state, reply.signals.len())
}

fn notes(state: &str) -> Value {
    let state: Value = serde_json::from_str(state).unwrap();
    state["extensionData"].clone()
}

#[tokio::test]
async fn a_conversation_has_no_checks_until_a_program_asks_for_them() {
    let (state, signals) = turn(false, "c1", None).await;
    assert_eq!((notes(&state), signals), (Value::Null, 0));
    let (state, signals) = turn(true, "c2", Some(state)).await;
    assert_eq!(signals, 1);
    // The waiting check belongs to both turns, also for a worker without the option.
    let saved = notes(&state);
    assert_ne!(saved, Value::Null);
    let (state, signals) = turn(false, "c3", Some(state)).await;
    assert_eq!((notes(&state), signals), (saved, 0));
}

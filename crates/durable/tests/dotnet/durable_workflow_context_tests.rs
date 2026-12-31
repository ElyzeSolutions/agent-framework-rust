//! What an executor does with its context in the scheduler.

use agent_framework_core::types::Result;
use agent_framework_workflows::{Context, Executor};
use serde_json::{Value, json};

use crate::bench::{Bench, single};

type Act = fn(&Context<String, String>) -> Result<()>;

/// Runs one step that does this with this shared state.
async fn step(state: Value, act: Act) -> Value {
    let mut bench = Bench::new(move || {
        let run = move |_: String, ctx: Context<String, String>| async move { Ok(act(&ctx)?) };
        single("context", &Executor::function("test", run).unwrap())
    });
    let turn = bench.start("context", "root", json!("go")).await;
    let mut input = turn.only().input().clone();
    input["state"] = state;
    let result = bench.activity(turn.only().name(), input).await;
    result.unwrap()
}

#[tokio::test]
async fn read_or_init_state_async_key_does_not_exist_calls_factory_and_queues_update_async() {
    let result = step(json!({}), |ctx| {
        let value = ctx.get_or_set_state("key", || "first".to_owned())?;
        assert_eq!(value, "first");
        Ok(())
    });
    assert_eq!(result.await["changed"], json!({"key": "first"}));
}

#[tokio::test]
async fn read_or_init_state_async_key_exists_returns_existing_value_async() {
    let result = step(json!({"key": "existing"}), |ctx| {
        let value: String = ctx.get_or_set_state("key", || unreachable!("the key has a value"))?;
        assert_eq!(value, "existing");
        Ok(())
    });
    assert_eq!(result.await["changed"], Value::Null);
}

#[tokio::test]
async fn read_or_init_state_async_value_type_missing_key_calls_factory_async() {
    let result = step(json!({}), |ctx| {
        assert_eq!(ctx.get_or_set_state("counter", || 42)?, 42);
        Ok(())
    });
    assert_eq!(result.await["changed"], json!({"counter": 42}));
}

#[tokio::test]
async fn add_event_async_adds_event_to_collection_async() {
    let result = step(json!({}), |ctx| {
        ctx.emit("test", "data".to_owned());
        Ok(())
    });
    let events = result.await["events"].clone();
    assert_eq!(events.as_array().unwrap().len(), 1);
    assert!(events[0].to_string().contains("data"), "{events}");
}

#[tokio::test]
async fn send_message_async_serializes_message_with_type_name_async() {
    let result = step(json!({}), |ctx| {
        ctx.send("hello".to_owned());
        Ok(())
    });
    let messages = result.await["messages"].clone();
    assert_eq!(messages.as_array().unwrap().len(), 1);
    let data = json!({"type": "string", "value": "hello"});
    assert_eq!(messages[0]["data"], data);
}

#[tokio::test]
async fn yield_output_async_adds_workflow_output_event_async() {
    let result = step(json!({}), |ctx| {
        ctx.output("result".to_owned());
        Ok(())
    });
    let output = json!({
        "type": "output",
        "executor_id": "test",
        "data": {"type": "string", "value": "result"},
    });
    assert_eq!(result.await["events"], json!([output]));
}

#[tokio::test]
async fn request_halt_async_sets_halt_requested_and_adds_event_async() {
    let result = step(json!({}), |ctx| {
        ctx.halt();
        // Two times is the same as one time.
        ctx.halt();
        Ok(())
    });
    let halted = json!({"type": "halted", "executor_id": "test"});
    assert_eq!(result.await["events"][0], halted);
}

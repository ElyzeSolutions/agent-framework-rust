//! JSON of a program goes through the scheduler as it is, also when it has a name that a Python program reads as an order.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, ChatResponse};
use agent_framework_durable::durabletask::wire::operation_result::ResultType;
use agent_framework_durable::durabletask::wire::{
    EntityBatchRequest, EntityBatchResult, OperationRequest,
};
use agent_framework_durable::{DurableRunRequest, Runner, Tasks, WorkflowClient};
use agent_framework_testkit::{FakeClient, Reply, in_time};
use agent_framework_workflows::{Context, Executor, SubWorkflow};
use serde_json::{Value, json};

use crate::bench::{Bench, Board, single};
use crate::host::{Host, Plain, chat};
use crate::state::map;
use crate::test_executors::one_call;

fn marked(is_marked: bool) -> Value {
    json!({
        "__durabletask_autoobject__": is_marked,
        "keep": [null, false, 0, "雪"],
        "nested": {"__durabletask_autoobject__": is_marked, "value": "nested"},
    })
}

/// An answer that carries this JSON.
fn carrying(value: &Value) -> Value {
    json!({
        "type": "agent_response",
        "messages": [{
            "role": "assistant",
            "contents": [{"type": "text", "text": "done"}],
            "additional_properties": {"opaque": value},
        }],
    })
}

fn opaque(answer: &Value) -> &Value {
    &answer["messages"][0]["additional_properties"]["opaque"]
}

/// The result of the first operation.
fn result_of(batch: &EntityBatchResult) -> Value {
    match &batch.results[0].result_type {
        Some(ResultType::Success(done)) => {
            serde_json::from_str(done.result.as_deref().unwrap()).unwrap()
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn test_native_worker_offloads_agent_state_and_preserves_duplicate_results() {
    for is_marked in [false, true] {
        let mut value = marked(is_marked);
        value["large"] = "x".repeat(300_000).into();
        let mut answer = carrying(&value);
        answer["type"] = "chat_response".into();
        let answer: ChatResponse = serde_json::from_value(answer).unwrap();
        let client = FakeClient::new([Reply::Whole(answer)]);
        let mut tasks = Tasks::new();
        chat(&client).register(&mut tasks).unwrap();
        let runner = Runner::new(Arc::new(tasks));
        let input = json!({
            "message": "go", "correlationId": "request", "options": {"metadata": value},
        });
        let batch = |state: Option<String>| EntityBatchRequest {
            instance_id: "@dafx-review@key".to_owned(),
            entity_state: state,
            operations: vec![OperationRequest {
                operation: "run".to_owned(),
                input: Some(input.to_string()),
                ..OperationRequest::default()
            }],
            ..EntityBatchRequest::default()
        };
        let first = in_time(runner.entity(batch(None))).await.unwrap();
        let result = result_of(&first);
        assert_eq!(opaque(&result), &value);
        assert_eq!(json!(client.requests()[0].options.metadata), value);
        // The scheduler gives the same item again.
        let again = in_time(runner.entity(batch(first.entity_state.clone())));
        let again = again.await.unwrap();
        assert_eq!(result_of(&again), result);
        assert_eq!(client.requests().len(), 1);
    }
}

#[tokio::test]
async fn test_registered_agent_input_and_native_entity_completion() {
    for is_marked in [false, true] {
        let value = marked(is_marked);
        let mut request: DurableRunRequest = one_call::request(true);
        request.options = map(json!({"metadata": value}));
        let played = one_call::ask(request, Ok(carrying(&value))).await;
        let input = played.calls[0].input.clone().unwrap();
        assert_eq!(input["options"]["metadata"], value);
        let answer: AgentResponse = one_call::response(&played);
        assert_eq!(opaque(&json!(answer)), &value);
        assert_eq!(played.calls.len(), 1);
    }
}

#[tokio::test]
async fn test_framework_state_reads_plain_json_through_real_state_shim() {
    for is_marked in [false, true] {
        let mut state = marked(is_marked);
        state["schemaVersion"] = "2.0.0".into();
        state["data"] = crate::state::empty("2.0.0")["data"].clone();
        let mut host = Host::new(Plain::say("done").durable()).with_state(&state);
        for turn in ["one", "two"] {
            host.say("go", turn).await;
            let saved = host.raw();
            for name in ["__durabletask_autoobject__", "keep", "nested"] {
                assert_eq!(saved[name], state[name]);
            }
        }
        // A read of a known answer writes nothing.
        let (before, writes) = (host.saved.clone(), host.writes);
        host.say("go", "two").await;
        assert_eq!((&host.saved, host.writes), (&before, writes));
    }
}

#[tokio::test]
async fn test_state_tag_does_not_coerce_nonobject_state() {
    let values = [
        json!(false),
        json!(0),
        json!(""),
        json!("text"),
        json!([]),
        json!([["key", "value"]]),
    ];
    for value in values {
        let mut host = Host::new(Plain::say("must not run").durable()).with_state(&value);
        let error = host
            .refuse(json!({"message": "go", "correlationId": "request"}))
            .await;
        assert!(error.message().contains("JSON object"), "{error}");
    }
}

/// The marker of the Python SDK is a name like any other one: a value keeps it on its whole way.
#[tokio::test]
async fn test_generated_workflow_preserves_native_start_and_child_result() {
    for is_marked in [false, true] {
        for is_nested in [false, true] {
            let value = marked(is_marked);
            let make = move || {
                let echo = |value: Value, ctx: Context<(), Value>| {
                    ctx.output(value);
                    async { Ok(()) }
                };
                let leaf = single("json-leaf", &Executor::function("echo", echo).unwrap());
                if !is_nested {
                    return leaf;
                }
                let child = SubWorkflow::new("child", &leaf).direct_output();
                single("json-parent", &child.build().unwrap())
            };
            let name = if is_nested {
                "json-parent"
            } else {
                "json-leaf"
            };
            let board = Board::default();
            let client = WorkflowClient::new(board.clone(), name).unwrap();
            client.start_as("root", value.clone()).await.unwrap();
            let started = board.started();
            let input: Value = started[0].input.clone().unwrap();

            let mut bench = Bench::new(make);
            let first = bench.start_as(&started[0].name, "root", None, &input).await;
            let end = bench.go_on("root", first).await;
            let outputs = end.outputs();
            let outputs: Vec<Value> = outputs.iter().map(|one| one.to_json().unwrap()).collect();
            assert_eq!(outputs, [value]);
            assert_eq!(bench.steps, ["dafx-json-leaf-echo"]);
            bench.same_after_restart("root", &end).await;
        }
    }
}

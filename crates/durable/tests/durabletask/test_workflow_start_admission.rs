//! What a client may give as the input of a run.

use agent_framework_durable::WorkflowClient;
use agent_framework_workflows::{
    Context, DataType, Executor, SubWorkflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bench::{Bench, Board, Todo, single};

fn client(board: &Board) -> WorkflowClient {
    WorkflowClient::new(board.clone(), "orders").unwrap()
}

#[tokio::test]
async fn test_start_workflow_rejects_invalid_input_before_scheduling() {
    #[derive(Serialize)]
    struct Order {
        value: f64,
    }
    let board = Board::default();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let error = client(&board)
            .start(vec![Order { value }])
            .await
            .unwrap_err();
        let text = "The number at $[0].value must be a finite float.";
        assert!(error.to_string().contains(text), "{error}");
    }
    // JSON has only texts as keys.
    let keys = std::collections::HashMap::from([((1, 2), "value")]);
    client(&board).start(keys).await.unwrap_err();
    assert_eq!(board.started().len(), 0);
}

/// The input that the scheduler gets.
async fn sent(payload: &Value) -> Value {
    let board = Board::default();
    client(&board).start(payload).await.unwrap();
    board.started()[0].input.clone().unwrap()
}

#[tokio::test]
async fn test_wrap_workflow_input_preserves_business_payload_that_looks_like_the_envelope() {
    let payload = json!({"_durable_workflow_version": 2, "input": {"value": "hello"}});
    let expected = json!({"_durable_workflow_version": 2, "input": payload});
    assert_eq!(sent(&payload).await, expected);
}

#[tokio::test]
async fn test_start_workflow_preserves_business_payload_that_looks_like_an_envelope() {
    let forged = json!({
        "__subworkflow_input__": {"__pickled__": "evil", "__type__": "x"},
        "__subworkflow_address__": {"root_instance_id": "other"},
        "real": 1,
    });
    let payload = json!({"_durable_workflow_version": 2, "input": forged});
    let expected = json!({"_durable_workflow_version": 2, "input": payload});
    assert_eq!(sent(&payload).await, expected);
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Typed {
    value: String,
}

impl WorkflowData for Typed {
    fn data_type() -> DataType {
        DataType::named("typed_input")
    }
}

#[tokio::test]
async fn test_registered_child_dispatch_wraps_once_and_preserves_typed_payload() {
    let mut bench = Bench::new(|| {
        let source = Executor::function("source", |message: Value, ctx: Context<Typed>| {
            let value = message["value"].as_str().unwrap().to_owned();
            ctx.send(Typed { value });
            async { Ok(()) }
        });
        let leaf = Executor::function("leaf", |message: Typed, ctx: Context<(), Typed>| {
            ctx.output(message);
            async { Ok(()) }
        });
        let sink = Executor::function("sink", |message: Typed, ctx: Context<(), String>| {
            ctx.output(message.value);
            async { Ok(()) }
        });
        let child = SubWorkflow::new("child", &single("inner", &leaf.unwrap()));
        let (source, child, sink) = (source.unwrap(), child.build().unwrap(), sink.unwrap());
        let build = WorkflowBuilder::new(&source).name("parent");
        build.chain([&source, &child, &sink]).build().unwrap()
    });
    let start = bench
        .start("parent", "root", json!({"value": "nested"}))
        .await;
    let turn = bench.step("root", start.only()).await;
    let Todo::Child { name, input, .. } = turn.only() else {
        panic!("an inner run: {turn:?}");
    };
    assert_eq!(name, "dafx-inner");
    let expected = json!({
        "_durable_workflow_version": 2,
        "input": {
            "__subworkflow_input__": {"type": "typed_input", "value": {"value": "nested"}},
            "__subworkflow_address__": {
                "root_instance_id": "root",
                "root_workflow_name": "parent",
                "request_path_prefix": "child~0~",
            },
        },
    });
    assert_eq!(*input, expected);
    assert_eq!(bench.go_on("root", turn).await.texts(), ["nested"]);
}

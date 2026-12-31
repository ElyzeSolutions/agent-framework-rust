//! Starts a workflow by its name.

use std::sync::Arc;

use agent_framework_durable::backend::MemoryHub;
use agent_framework_durable::{DurableWorkflow, Tasks, Worker, WorkflowClient};
use agent_framework_testkit::in_time;
use agent_framework_workflows::DataValue;
use serde_json::json;

use crate::bench::{Board, single, sink};

#[tokio::test]
async fn run_async_by_name_is_case_insensitive_async() {
    let mut tasks = Tasks::new();
    let make = || Ok(single("TestWorkflow", &sink("start")));
    let workflow = DurableWorkflow::new(make).unwrap();
    workflow.register(&mut tasks).unwrap();
    let hub = MemoryHub::new();
    let worker = Worker::default();
    let worker = worker.start_in_memory(&hub, Arc::new(tasks)).unwrap();
    let client = WorkflowClient::new(hub, "testWORKFLOW").unwrap();
    let outputs = in_time(client.run("hello")).await.unwrap();
    let texts: Vec<_> = outputs
        .iter()
        .filter_map(DataValue::get::<String>)
        .collect();
    assert_eq!(texts, ["hello"]);
    worker.stop().await.unwrap();
}

#[tokio::test]
async fn stream_async_by_name_schedules_orchestration_for_registered_workflow_async() {
    let board = Board::default();
    let client = WorkflowClient::new(board.clone(), "TestWorkflow").unwrap();
    let run = client.launch("hello").await.unwrap();
    let [started] = &*board.started() else {
        panic!("one start");
    };
    assert_eq!(
        (&*started.id, &*started.name),
        (run.id(), "dafx-TestWorkflow")
    );
    assert_eq!(started.input.as_ref().unwrap()["input"], json!("hello"));
}

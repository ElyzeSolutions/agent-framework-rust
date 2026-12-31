//! Each request gets a workflow of its own.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::ErrorKind;
use agent_framework_foundry_hosting::{WorkflowSource, WorkflowTurn};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    DataValue, InMemoryCheckpointStorage, SubWorkflow, Workflow, WorkflowBuilder,
};

use crate::flows::{counter, counting, text_of, workflow};

/// Neither an input nor an answer, or both, cannot be written in Rust. An empty list and an empty id can.
#[test]
fn test_turn_rejects_invalid_shape() {
    let none = Vec::<(String, DataValue)>::new();
    let value = || DataValue::new(true);
    for replies in [
        none,
        vec![(String::new(), value())],
        vec![("r".to_owned(), value()), ("r".to_owned(), value())],
    ] {
        let error = WorkflowTurn::replies(replies).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}

fn source(make: impl Fn() -> Workflow + Send + Sync + 'static) -> WorkflowSource<()> {
    WorkflowSource::new(move |_| {
        let workflow = make();
        async move { Ok(workflow) }
    })
}

async fn assert_shared(source: &WorkflowSource<()>) {
    let request = Arc::new(());
    in_time(source.resolve(&request)).await.unwrap();
    let second = in_time(source.resolve(&request)).await;
    assert!(text_of(second).contains("cannot share"));
}

#[tokio::test]
async fn test_resolver_requires_fresh_built_graphs_and_resources() {
    let shared = counting();
    assert_shared(&source(move || shared.clone())).await;
    let executor = counter("counter");
    assert_shared(&source(move || workflow(&executor))).await;

    let stored = source(|| {
        let storage = Arc::new(InMemoryCheckpointStorage::new());
        let start = counter("counter");
        let build = WorkflowBuilder::new(&start).checkpoints(storage);
        build.build().unwrap()
    });
    let refused = in_time(stored.resolve(&Arc::new(()))).await;
    assert!(text_of(refused).contains("without a store"));
}

#[tokio::test]
async fn test_resolver_rejects_executors_shared_through_fresh_subworkflow_wrappers() {
    let inner = counter("inner");
    assert_shared(&source(move || {
        let build = SubWorkflow::new("sub", &workflow(&inner));
        workflow(&build.build().unwrap())
    }))
    .await;
}

#[tokio::test]
async fn test_resolver_accepts_fresh_graphs_after_previous_graphs_are_released() {
    let source = source(counting);
    for _ in 0..5 {
        in_time(source.resolve(&Arc::new(()))).await.unwrap();
    }
}

#[tokio::test]
async fn test_request_aware_async_factory() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let made = Arc::new(AtomicUsize::new(0));
    let (requests, count) = (Arc::clone(&seen), Arc::clone(&made));
    let source = WorkflowSource::new(move |request: Arc<String>| {
        let (requests, count) = (Arc::clone(&requests), Arc::clone(&count));
        async move {
            tokio::task::yield_now().await;
            requests.lock().unwrap().push(String::clone(&request));
            count.fetch_add(1, Ordering::Relaxed);
            Ok(counting())
        }
    });
    let first = in_time(source.resolve(&Arc::new("one".to_owned()))).await;
    let second = in_time(source.resolve(&Arc::new("two".to_owned()))).await;
    let (first, second) = (first.unwrap(), second.unwrap());
    let start = |workflow: &Workflow| workflow.graph().executors()[0].clone();
    assert!(!start(&first).is_same(&start(&second)));
    assert_eq!(*seen.lock().unwrap(), ["one", "two"]);
    assert_eq!(made.load(Ordering::Relaxed), 2);
}

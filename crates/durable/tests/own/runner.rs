//! Items of the scheduler without a worker, as a host such as Azure Functions brings them.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::durabletask::task_registry::Orchestration;
use agent_framework_durable::durabletask::wire::{EntityBatchRequest, OperationRequest};
use agent_framework_durable::worker::{ActivityCall, EntityCall, EntityReply, Fault, StateWrite};
use agent_framework_durable::{Runner, Tasks};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};
use tokio::sync::Notify;

type Reply<T> = BoxFuture<'static, Result<T, Fault>>;

fn failed(text: &str) -> Fault {
    Fault::Failed(Error::new(ErrorKind::Other, text))
}

fn batch(operations: &[&str]) -> EntityBatchRequest {
    let operations = operations.iter().map(|name| OperationRequest {
        operation: (*name).to_owned(),
        input: Some("1".to_owned()),
        ..OperationRequest::default()
    });
    EntityBatchRequest {
        instance_id: "@counter@a".to_owned(),
        operations: operations.collect(),
        ..EntityBatchRequest::default()
    }
}

fn counter(call: EntityCall) -> Reply<EntityReply> {
    Box::pin(async move {
        match call.operation.as_str() {
            "add" => {
                let old = call.state.as_deref().unwrap_or("0");
                let old: i64 = serde_json::from_str(old).unwrap();
                Ok(EntityReply {
                    state: StateWrite::Replace((old + 1).to_string()),
                    result: Some(json!(old + 1)),
                    ..EntityReply::default()
                })
            }
            "again" => Err(Fault::Redeliver),
            "fail" => Err(failed("no")),
            _ => panic!("the test wants a panic"),
        }
    })
}

fn step(call: ActivityCall) -> Reply<Value> {
    Box::pin(async move {
        match call.input.as_str() {
            Some("again") => Err(Fault::Redeliver),
            Some("fail") => Err(failed("it broke")),
            Some("panic") => panic!("the test wants a panic"),
            _ => Ok(json!([call.instance, call.input])),
        }
    })
}

fn runner() -> Runner {
    let mut tasks = Tasks::new();
    tasks.entity("counter", counter).unwrap();
    tasks.activity("step", "", step).unwrap();
    let code = |_: &mut Orchestration<'_, '_>, input: Value| Ok(input);
    tasks.orchestration("flow", "1.0", [], code).unwrap();
    let names = tasks.names();
    assert_eq!(names.entities, ["counter"]);
    assert_eq!(names.activities[0].name, "step");
    let flow = &names.orchestrations[0];
    assert_eq!((flow.name.as_str(), flow.version.as_str()), ("flow", "1.0"));
    Runner::new(Arc::new(tasks))
}

#[test]
fn each_version_of_an_orchestration_has_its_own_code() {
    let mut tasks = Tasks::new();
    let code = |_: &mut Orchestration<'_, '_>, _: Value| Ok(Value::Null);
    for version in ["", "2", "1"] {
        tasks.orchestration("publish", version, [], code).unwrap();
        let again = tasks.orchestration("publish", version, [], code);
        assert!(again.is_err(), "{version}");
    }
    assert_eq!(tasks.names().orchestrations.len(), 3);
}

#[tokio::test]
async fn a_step_gives_its_result_or_says_why_not() {
    let runner = runner();
    let run = async |input: &str| in_time(runner.activity("step", "", "run-1", json!(input))).await;
    assert_eq!(run("a").await.unwrap(), json!(["run-1", "a"]));
    assert!(matches!(run("again").await, Err(Fault::Redeliver)));
    for (input, text) in [("fail", "it broke"), ("panic", "panicked")] {
        let Err(Fault::Failed(error)) = run(input).await else {
            panic!("{input} must fail");
        };
        assert!(error.message().contains(text), "{}", error.message());
    }
    let unknown = in_time(runner.activity("nobody", "", "run-1", json!(1))).await;
    assert!(matches!(unknown, Err(Fault::Failed(_))));
    // An item that failed holds no place.
    in_time(runner.stop(Duration::from_secs(60))).await;
}

#[tokio::test]
async fn each_version_of_a_step_has_its_own_code() {
    let mut tasks = Tasks::new();
    for version in ["", "1", "2"] {
        let code = move |_: ActivityCall| -> Reply<Value> {
            Box::pin(std::future::ready(Ok(json!(version))))
        };
        tasks.activity("step", version, code).unwrap();
    }
    let runner = Runner::new(Arc::new(tasks));
    for version in ["", "1", "2"] {
        let done = in_time(runner.activity("step", version, "run-1", Value::Null)).await;
        assert_eq!(done.unwrap(), json!(version));
    }
    let unknown = in_time(runner.activity("step", "3", "run-1", Value::Null)).await;
    assert!(matches!(unknown, Err(Fault::Failed(_))));
}

#[tokio::test]
async fn a_batch_of_an_entity_gives_one_answer() {
    let runner = runner();
    let done = in_time(runner.entity(batch(&["add", "fail", "panic", "add"]))).await;
    let done = done.unwrap();
    assert_eq!(done.entity_state.as_deref(), Some("2"));
    assert_eq!(done.results.len(), 4);
    assert_eq!(done.completion_token, "");
    let again = in_time(runner.entity(batch(&["add", "again"]))).await;
    assert!(matches!(again, Err(Fault::Redeliver)));
}

/// Each item holds a thread, and its code needs one more. More items than threads must not wait for each other for ever.
#[tokio::test]
async fn many_items_at_once_leave_threads_for_their_code() {
    let mut tasks = Tasks::new();
    let handler = |_: ActivityCall| -> Reply<Value> {
        Box::pin(async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let read = tokio::task::spawn_blocking(|| json!("read")).await;
            Ok(read.unwrap())
        })
    };
    tasks.activity("read", "", handler).unwrap();
    let runner = Runner::new(Arc::new(tasks));
    let all = (0..700).map(|_| runner.activity("read", "", "run-1", Value::Null));
    let all = in_time(futures_util::future::join_all(all)).await;
    assert!(all.into_iter().all(|one| one.unwrap() == json!("read")));
}

/// The first signal lets the running item end, and new ones go back. The second one asks the item to give itself back.
#[tokio::test]
async fn a_stop_waits_for_running_items_and_takes_no_new_one() {
    let (started, calls) = (Arc::new(Notify::new()), Arc::new(AtomicU32::new(0)));
    let (tell, count) = (Arc::clone(&started), Arc::clone(&calls));
    let mut tasks = Tasks::new();
    let handler = move |call: EntityCall| -> Reply<EntityReply> {
        count.fetch_add(1, Ordering::SeqCst);
        let tell = Arc::clone(&tell);
        Box::pin(async move {
            tell.notify_one();
            call.ending.stopped().await;
            Err(Fault::Redeliver)
        })
    };
    tasks.entity("counter", handler).unwrap();
    let runner = Runner::new(Arc::new(tasks));
    let working = tokio::spawn({
        let runner = runner.clone();
        async move { runner.entity(batch(&["add"])).await }
    });
    in_time(started.notified()).await;
    in_time(runner.stop(Duration::from_millis(50))).await;
    let end = in_time(working).await.unwrap();
    assert!(matches!(end, Err(Fault::Redeliver)));
    let late = in_time(runner.entity(batch(&["add"]))).await;
    assert!(matches!(late, Err(Fault::Redeliver)));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// A host can drop a request, for example when its caller is gone. The code goes on in its thread, so its place is not free.
#[tokio::test]
async fn a_dropped_request_keeps_its_place_until_its_work_ends() {
    let (started, go) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let ended = Arc::new(AtomicU32::new(0));
    let (tell, wait, count) = (Arc::clone(&started), Arc::clone(&go), Arc::clone(&ended));
    let mut tasks = Tasks::new();
    let handler = move |_: ActivityCall| -> Reply<Value> {
        let (tell, wait, count) = (Arc::clone(&tell), Arc::clone(&wait), Arc::clone(&count));
        Box::pin(async move {
            tell.notify_one();
            wait.notified().await;
            count.fetch_add(1, Ordering::SeqCst);
            Ok(Value::Null)
        })
    };
    tasks.activity("slow", "", handler).unwrap();
    let runner = Runner::new(Arc::new(tasks));
    let request = tokio::spawn({
        let runner = runner.clone();
        async move { runner.activity("slow", "", "run-1", Value::Null).await }
    });
    in_time(started.notified()).await;
    request.abort();
    assert!(in_time(request).await.unwrap_err().is_cancelled());

    let mut stop = tokio::spawn(async move { runner.stop(Duration::from_secs(60)).await });
    let is_early = tokio::time::timeout(Duration::from_millis(100), &mut stop).await;
    // Before the check, because the end of a test waits for its threads.
    go.notify_one();
    assert!(is_early.is_err(), "the work still runs");
    in_time(stop).await.unwrap();
    assert_eq!(ended.load(Ordering::SeqCst), 1);
}

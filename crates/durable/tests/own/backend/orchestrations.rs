//! Orchestrations: steps, events, timers, versions.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::backend::{RunPhase, RunStart};
use agent_framework_durable::durabletask::task_registry::Orchestration;
use agent_framework_durable::worker::{ActivityCall, Fault};
use agent_framework_durable::{Backend, MemoryHub, Tasks};
use agent_framework_testkit::ManualClock;
use serde_json::{Value, json};

use super::{counter, id, start, until, until_end, until_state, until_status};

const MONTH: Duration = Duration::from_hours(30 * 24);

/// Doubles the input, asks a person, and gives up after a month.
#[expect(
    clippy::needless_pass_by_value,
    reason = "the SDK gives the input by value"
)]
fn approval(context: &mut Orchestration<'_, '_>, input: Value) -> anyhow::Result<Value> {
    let doubled = context.call_activity("double", &input, None)?;
    context.context.set_status(json!({"phase": "waiting"}));
    let answer = context.context.wait_any_event(&["decision"], MONTH)?;
    let Some((_, decision)) = answer else {
        return Ok(json!("expired"));
    };
    let counted = context.call_entity(&id("total"), "add", Some(&doubled))?;
    Ok(json!([decision, counted]))
}

pub(super) fn tasks(calls: &Arc<AtomicU32>) -> Arc<Tasks> {
    let calls = Arc::clone(calls);
    let double = move |call: ActivityCall| -> BoxFuture<'static, Result<Value, Fault>> {
        calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let number = call.input.as_i64().ok_or(Fault::Failed(Error::new(
                ErrorKind::InvalidValue,
                "not a number",
            )))?;
            Ok(json!(number * 2))
        })
    };
    let mut tasks = Tasks::new();
    tasks.entity("counter", counter).unwrap();
    tasks.activity("double", "", double).unwrap();
    let names = ["double".to_owned()];
    tasks
        .orchestration("approval", "", names, approval)
        .unwrap();
    Arc::new(tasks)
}

/// Runs a whole orchestration. The test for the emulator uses it too.
pub(super) async fn run_to_the_end(backend: &dyn Backend, run: &str) {
    assert!(backend.run(run).await.unwrap().is_none());
    let begin = || RunStart::new(run, "approval", Some(json!(21)));
    backend.start(begin()).await.unwrap();
    until_status(backend, run, json!({"phase": "waiting"})).await;
    let error = backend.start(begin()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let decision = Some(json!({"approved": true}));
    backend.raise(run, "decision", decision).await.unwrap();
    let state = until_end(backend, run).await;
    assert_eq!(state.phase, RunPhase::Completed);
    assert_eq!(state.output, Some(json!([{"approved": true}, 42])));
    // An id stays in use after the end, so a second start cannot do the work again.
    backend.start(begin()).await.unwrap_err();
    assert!(backend.purge(run).await.unwrap());
    assert!(!backend.purge(run).await.unwrap());
    assert!(backend.run(run).await.unwrap().is_none());
}

#[tokio::test]
async fn a_run_calls_a_step_waits_for_a_person_and_calls_an_entity() {
    let calls = Arc::default();
    let hub = MemoryHub::new();
    let _worker = start(&hub, tasks(&calls));
    run_to_the_end(&hub, "run-1").await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    until_state(&hub, "total", Some("42")).await;
}

#[tokio::test]
async fn a_finished_step_does_not_run_again_in_the_next_worker() {
    let calls = Arc::default();
    let clock = ManualClock::new();
    let hub = MemoryHub::with_clock(Arc::new(clock.clone()));
    let worker = start(&hub, tasks(&calls));
    let begin = RunStart::new("run-1", "approval", Some(json!(1)));
    hub.start(begin).await.unwrap();
    until_status(&hub, "run-1", json!({"phase": "waiting"})).await;
    drop(worker);
    let _next = start(&hub, tasks(&calls));
    clock.advance(MONTH + Duration::from_secs(1));
    let state = until_end(&hub, "run-1").await;
    assert_eq!(state.output, Some(json!("expired")));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_failed_step_and_a_panic_are_failures_of_the_run() {
    let mut tasks = Tasks::new();
    let code = |_: &mut Orchestration<'_, '_>, _: Value| -> anyhow::Result<Value> {
        panic!("the test wants a panic")
    };
    tasks.orchestration("panics", "", [], code).unwrap();
    let step = |call: ActivityCall| -> BoxFuture<'static, Result<Value, Fault>> {
        assert_eq!((call.name.as_str(), call.number), ("step", 0));
        Box::pin(async { Err(Fault::Failed(Error::new(ErrorKind::Other, "it broke"))) })
    };
    tasks.activity("step", "", step).unwrap();
    let code = |context: &mut Orchestration<'_, '_>, input: Value| {
        context.call_activity("step", &input, None)
    };
    let names = ["step".to_owned()];
    tasks.orchestration("fails", "", names, code).unwrap();
    let hub = MemoryHub::new();
    let _worker = start(&hub, Arc::new(tasks));
    for (name, text) in [("panics", "panicked"), ("fails", "it broke")] {
        hub.start(RunStart::new(name, name, None)).await.unwrap();
        let state = until_end(&hub, name).await;
        assert_eq!(state.phase, RunPhase::Failed);
        let failure = state.failure.unwrap();
        assert!(failure.message.contains(text), "{}", failure.message);
        assert!(!format!("{failure:?}").contains(text));
    }
}

/// A run keeps the code of its start. A worker without that code leaves it alone.
#[tokio::test]
async fn a_worker_without_the_version_leaves_the_run_alone() {
    let with = |versions: &[&'static str]| {
        let mut tasks = Tasks::new();
        for &version in versions {
            let code = move |_: &mut Orchestration<'_, '_>, _: Value| Ok(json!(version));
            tasks.orchestration("flow", version, [], code).unwrap();
        }
        Arc::new(tasks)
    };
    let hub = MemoryHub::new();
    let _new = start(&hub, with(&["2.0"]));
    for version in ["1.0", "2.0"] {
        let mut begin = RunStart::new(format!("run-{version}"), "flow", None);
        version.clone_into(&mut begin.version);
        hub.start(begin).await.unwrap();
    }
    let state = until_end(&hub, "run-2.0").await;
    assert_eq!(state.output, Some(json!("2.0")));
    let old = hub.run("run-1.0").await.unwrap().unwrap();
    assert_eq!(
        (old.phase, old.version.as_str()),
        (RunPhase::Pending, "1.0")
    );
    let _both = start(&hub, with(&["1.0", "2.0"]));
    assert_eq!(until_end(&hub, "run-1.0").await.output, Some(json!("1.0")));
}

#[tokio::test]
async fn a_run_can_be_ended_and_what_is_not_there_is_an_error() {
    let hub = MemoryHub::new();
    let _worker = start(&hub, tasks(&Arc::default()));
    let begin = RunStart::new("run-1", "approval", Some(json!(1)));
    hub.start(begin).await.unwrap();
    hub.terminate("run-1").await.unwrap();
    let state = until(&hub, "run-1", |state| state.phase.is_final()).await;
    assert_eq!(state.phase, RunPhase::Terminated);
    for error in [
        hub.raise("nobody", "decision", None).await.unwrap_err(),
        hub.terminate("nobody").await.unwrap_err(),
        hub.start(RunStart::new("@a@b", "approval", None))
            .await
            .unwrap_err(),
        hub.start(RunStart::new("x", "", None)).await.unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    }
}

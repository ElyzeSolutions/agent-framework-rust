//! The end of a run: its time is over, or its caller is gone.

use std::collections::HashSet;
use std::thread;
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use agent_framework_hyperlight::HyperlightOptions;
use agent_framework_testkit::in_time;
use serde_json::{Value, json};
use tokio::time::sleep;

use crate::common::{
    Fake, TOO_LONG, details, eventually, execute, provider, said, texts, with_time, with_tools,
};
use crate::helpers::{Gate, start};

fn time(milliseconds: u64) -> HyperlightOptions {
    with_time(milliseconds, HyperlightOptions::default())
}

/// Code that does not end, code that waits for a tool, and code that ends after its tool.
fn interruptible() -> Fake {
    Fake::new(|stage, code| {
        match code {
            "guest" => return Err(stage.wait_for_kill()),
            "host" => {
                if stage.call("wait", Value::Null).is_err() {
                    return Err(stage.wait_for_kill());
                }
            }
            "final_host" => assert!(stage.call("wait", Value::Null).is_err()),
            _ => {}
        }
        Ok(said("ok\n"))
    })
}

struct OpenAtDrop(Gate);

impl Drop for OpenAtDrop {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// A tool that waits. The gates say that it began, that it can end, and that it is gone.
fn waiting() -> (Tool, [Gate; 3]) {
    let gates = [Gate::default(), Gate::default(), Gate::default()];
    let schema = json!({"type": "object", "properties": {}});
    let [entered, release, gone] = gates.clone();
    let tool = Tool::with_schema("wait", "", schema, move |_: JsonMap, _| {
        let (entered, release, gone) = (entered.clone(), release.clone(), gone.clone());
        async move {
            let _gone = OpenAtDrop(gone);
            entered.open();
            eventually(|| release.is_open()).await;
            "done"
        }
    });
    (tool, gates)
}

#[tokio::test]
async fn test_cold_execution_excludes_queue_time_but_preserves_initialization_cost() {
    // The second run waits longer than its own time.
    let (tool, [entered, release, _]) = waiting();
    let fake = interruptible();
    let sandboxes = fake.sandboxes();
    let patient = provider(
        &sandboxes,
        with_time(20_000, with_tools(vec![tool.clone()])),
    )
    .tool();
    let quick = provider(&sandboxes, with_time(500, with_tools(vec![tool]))).tool();
    let first = start(&patient, "host");
    eventually(|| entered.is_open()).await;
    let second = start(&quick, "cold");
    sleep(Duration::from_millis(700)).await;
    release.open();
    assert_eq!(texts(&second.await.unwrap()), ["ok\n"]);
    assert_eq!(texts(&first.await.unwrap()), ["ok\n"]);
    assert_eq!(fake.codes(), ["host", "cold"]);

    // The start of the sandbox belongs to the time of the run.
    let slow = interruptible().before(|_, step| {
        if step == "start" {
            thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    });
    let contents = execute(&provider(&slow.sandboxes(), time(100)).tool(), "cold").await;
    assert_eq!(details(&contents), Some(TOO_LONG));
    assert_eq!(slow.codes(), [""; 0]);
}

#[tokio::test]
async fn test_initialization_interruption_cleans_up_and_allows_recreation() {
    for wanted in ["start", "warm_up", "save"] {
        for (is_stopped, detailed_errors) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let (entered, release) = (Gate::default(), Gate::default());
            let gates = (entered.clone(), release.clone());
            let fake = interruptible().before(move |stage, step| {
                if stage.number != 1 || step != wanted {
                    return Ok(());
                }
                gates.0.open();
                if step == "warm_up" {
                    return Err(stage.wait_for_kill());
                }
                gates.1.wait();
                Ok(())
            });
            let options = HyperlightOptions {
                detailed_errors,
                ..time(if is_stopped { 10_000 } else { 300 })
            };
            let tool = provider(&fake.sandboxes(), options).tool();
            let run = start(&tool, "None");
            eventually(|| entered.is_open()).await;
            if is_stopped {
                run.abort();
                assert!(in_time(run).await.unwrap_err().is_cancelled());
                release.open();
            } else {
                sleep(Duration::from_millis(320)).await;
                release.open();
                assert_eq!(details(&in_time(run).await.unwrap()), Some(TOO_LONG));
            }
            let is_gone = || fake.steps(1).iter().any(|step| step == "drop");
            eventually(is_gone).await;
            assert!(!fake.steps(1).iter().any(|step| step == "run"));

            assert_eq!(texts(&execute(&tool, "None").await), ["ok\n"]);
            assert_eq!(fake.setups().len(), 2);
            assert!(fake.steps(2).iter().any(|step| step == "run"));
            let mut events = fake.events();
            events.retain(|event| event.sandbox == 1);
            let threads: HashSet<_> = events.iter().map(|event| event.thread).collect();
            assert_eq!(threads.len(), 1);
            assert!(!threads.contains(&thread::current().id()));
        }
    }
}

#[tokio::test]
async fn test_timeout_returns_error_and_allows_reuse() {
    let fake = interruptible();
    let tool = provider(&fake.sandboxes(), time(300)).tool();
    let contents = execute(&tool, "guest").await;
    assert_eq!(contents.len(), 1);
    assert_eq!(details(&contents), Some(TOO_LONG));
    assert_eq!(texts(&execute(&tool, "None").await), ["ok\n"]);
    assert_eq!(fake.setups().len(), 1);
}

#[tokio::test]
async fn test_timeout_after_final_host_callback_returns_error_and_allows_reuse() {
    let (tool, [_, _, gone]) = waiting();
    let fake = interruptible();
    let options = with_time(300, with_tools(vec![tool]));
    let tool = provider(&fake.sandboxes(), options).tool();
    // The code comes to its end, but too late. The tool never does.
    assert_eq!(details(&execute(&tool, "final_host").await), Some(TOO_LONG));
    assert!(gone.is_open());
    assert_eq!(texts(&execute(&tool, "None").await), ["ok\n"]);
    assert_eq!(fake.setups().len(), 1);
}

#[test]
fn test_cancellation_before_default_executor_start_does_not_wait_or_create_sandbox() {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    let runtime = runtime.enable_all().max_blocking_threads(1).build();
    runtime.unwrap().block_on(async {
        let fake = interruptible();
        let tool = provider(&fake.sandboxes(), time(10_000)).tool();
        let release = Gate::default();
        let blocker = {
            let release = release.clone();
            tokio::task::spawn_blocking(move || release.wait())
        };
        let run = start(&tool, "None");
        sleep(Duration::from_millis(50)).await;
        run.abort();
        assert!(in_time(run).await.unwrap_err().is_cancelled());
        assert!(!blocker.is_finished());
        release.open();
        blocker.await.unwrap();
        assert_eq!((fake.setups().len(), fake.kills()), (0, 0));
        assert_eq!(texts(&execute(&tool, "None").await), ["ok\n"]);
    });
}

#[tokio::test]
async fn test_repeated_cancellation_waits_for_host_callback_to_finish() {
    // Here the tool runs in the task of the caller, so it goes away with it. Nobody waits.
    let (tool, [entered, release, gone]) = waiting();
    let fake = interruptible();
    let options = with_time(10_000, with_tools(vec![tool]));
    let tool = provider(&fake.sandboxes(), options).tool();
    let run = start(&tool, "host");
    eventually(|| entered.is_open()).await;
    run.abort();
    run.abort();
    assert!(in_time(run).await.unwrap_err().is_cancelled());
    assert!(gone.is_open() && !release.is_open());
    assert_eq!(texts(&execute(&tool, "None").await), ["ok\n"]);
    assert_eq!(fake.setups().len(), 1);
}

#[tokio::test]
async fn test_queued_cancellation_does_not_wait_for_or_interrupt_another_invocation() {
    let (tool, [entered, release, _]) = waiting();
    let fake = interruptible();
    let options = with_time(10_000, with_tools(vec![tool]));
    let tool = provider(&fake.sandboxes(), options).tool();
    let active = start(&tool, "host");
    eventually(|| entered.is_open()).await;
    let queued = start(&tool, "guest");
    sleep(Duration::from_millis(50)).await;
    queued.abort();
    assert!(in_time(queued).await.unwrap_err().is_cancelled());
    assert!(!active.is_finished());
    release.open();
    assert_eq!(texts(&in_time(active).await.unwrap()), ["ok\n"]);
    assert_eq!(texts(&execute(&tool, "None").await), ["ok\n"]);
    assert_eq!(fake.codes(), ["host", "None"]);
    assert_eq!((fake.setups().len(), fake.kills()), (1, 0));
}

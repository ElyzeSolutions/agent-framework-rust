//! Streams that end, fail or are dropped.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::Result;
use agent_framework_workflows::{Any, Context, Executor, RunState, WorkflowBuilder, WorkflowEvent};
use futures_util::StreamExt as _;
use tokio::sync::Notify;

use super::{increment, number, only};
use crate::helpers::soon;
use crate::logs::logs_during;

/// Counts when it is dropped.
struct Cleanup(Arc<AtomicUsize>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Yields its input, then works without an end.
fn suspended(started: &Arc<Notify>, closed: &Arc<AtomicUsize>) -> Executor {
    let (started, closed) = (Arc::clone(started), Arc::clone(closed));
    let handler = move |message: String, ctx: Context<String, String>| {
        let (started, cleanup) = (Arc::clone(&started), Cleanup(Arc::clone(&closed)));
        async move {
            let _cleanup = cleanup;
            ctx.output(message);
            started.notify_one();
            std::future::pending::<()>().await;
            Ok(())
        }
    };
    Executor::function("live", handler).unwrap()
}

#[tokio::test]
async fn test_public_stream_close_immediately_drains_live_executor_without_gc() {
    let (started, closed) = (Arc::new(Notify::new()), Arc::new(AtomicUsize::new(0)));
    let workflow = only(&suspended(&started, &closed));
    let mut stream = workflow.run("visible".to_owned()).stream();
    soon(async {
        while let Some(event) = stream.next().await {
            if event.unwrap().name() == "output" {
                break;
            }
        }
    })
    .await;
    assert_eq!(closed.load(Ordering::SeqCst), 0);
    // A drop closes the stream, and the executor is gone at once.
    drop(stream);
    assert_eq!(closed.load(Ordering::SeqCst), 1);
    assert_eq!(workflow.status(), RunState::Cancelled);
}

#[tokio::test]
async fn test_owned_workflow_iterators_preserve_completion_and_original_failure() {
    for fail in [false, true] {
        let closed = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&closed);
        let handler = move |message: String, ctx: Context<String, String>| {
            let cleanup = Cleanup(Arc::clone(&count));
            async move {
                let _cleanup = cleanup;
                ctx.output(message);
                if fail {
                    return Err("original executor failure".into());
                }
                Ok(())
            }
        };
        let workflow = only(&Executor::function("finish", handler).unwrap());
        let stream = workflow.run("visible".to_owned()).stream();
        let result = soon(stream.finish()).await;
        if fail {
            let text = result.unwrap_err().to_string();
            assert!(text.contains("original executor failure"), "{text}");
        } else {
            let result = result.unwrap();
            assert_eq!(result.outputs::<String>(), ["visible"]);
            assert_eq!(result.final_state(), Some(RunState::Idle));
        }
        assert_eq!(closed.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn test_cancelled_workflow_consumer_drains_owned_executor_before_returning() {
    let (started, closed) = (Arc::new(Notify::new()), Arc::new(AtomicUsize::new(0)));
    let workflow = only(&suspended(&started, &closed));
    let stream = workflow.run("never read".to_owned()).stream();
    let consumer = tokio::spawn(stream.finish());
    soon(started.notified()).await;
    consumer.abort();
    let end: std::result::Result<Result<_>, _> = consumer.await;
    assert!(end.unwrap_err().is_cancelled());
    assert_eq!(closed.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_workflow_unconsumed_stream_releases_run_lock() {
    let workflow = only(&increment("unconsumed_stream_exec", 3, 1));
    drop(workflow.run(number(0)).stream());
    let result = workflow.run(number(0)).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn test_workflow_abandoned_stream_finalizes_without_context_errors() {
    let workflow = only(&increment("abandoned_stream_exec", 3, 1));
    let ((), logs) = logs_during(async {
        let mut stream = workflow.run(number(0)).stream();
        let first = stream.next().await.unwrap().unwrap();
        assert!(matches!(first, WorkflowEvent::Started));
        drop(stream);
        tokio::task::yield_now().await;
    })
    .await;
    assert!(
        logs.iter().all(|line| !line.starts_with("ERROR")),
        "{logs:?}"
    );
}

#[tokio::test]
async fn test_workflow_unawaited_run_coroutine_releases_run_lock() {
    let workflow = only(&increment("unawaited_run_exec", 3, 1));
    drop(workflow.run(number(0)).into_future());
    let result = workflow.run(number(0)).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn test_workflow_partial_stream_does_not_clobber_successor_active_run() {
    let workflow = only(&increment("stale_finalizer_exec", 100, 1));
    let mut first = workflow.run(number(0)).stream();
    first.next().await.unwrap().unwrap();
    drop(first);
    // The dropped run is over. The next one has the workflow for itself.
    let mut second = workflow.run(number(0)).stream();
    second.next().await.unwrap().unwrap();
    let error = workflow.run(number(0)).await.unwrap_err();
    assert!(error.message().contains("Workflow is already running"));
    drop(second);
    workflow.run(number(0)).await.unwrap();
}

#[tokio::test]
async fn test_workflow_serializes_concurrent_delivery_to_same_executor() {
    #[derive(Default)]
    struct Seen {
        active: usize,
        most: usize,
        received: Vec<String>,
    }
    let source = |id: &str, label: &'static str| {
        let handler = move |_: String, ctx: Context<String>| async move {
            ctx.send(label.to_owned());
            Ok(())
        };
        Executor::function(id, handler).unwrap()
    };
    let seen = Arc::new(Mutex::new(Seen::default()));
    let shared = Arc::clone(&seen);
    let handler = move |text: String, _: Context| {
        let seen = Arc::clone(&shared);
        async move {
            {
                let mut seen = seen.lock().unwrap();
                seen.active += 1;
                seen.most = seen.most.max(seen.active);
            }
            tokio::task::yield_now().await;
            let mut seen = seen.lock().unwrap();
            seen.received.push(text);
            seen.active -= 1;
            Ok(())
        }
    };
    let target = Executor::function("target", handler).unwrap();
    let start = source("start", "go");
    let (a, b) = (source("a", "from_a"), source("b", "from_b"));
    let workflow = WorkflowBuilder::new(&start)
        .edge(&start, &a)
        .edge(&start, &b)
        .edge(&a, &target)
        .edge(&b, &target)
        .build()
        .unwrap();
    workflow.run("go".to_owned()).await.unwrap();
    let mut seen = seen.lock().unwrap();
    assert_eq!(seen.most, 1);
    seen.received.sort();
    assert_eq!(seen.received, ["from_a", "from_b"]);
}

/// Python makes one lock for each event loop. Here one executor works in several runtimes at the same time.
#[test]
fn test_executor_serialization_lock_is_loop_scoped() {
    let echo = Executor::function(
        "noop",
        |text: String, ctx: Context<Any, String>| async move {
            tokio::task::yield_now().await;
            ctx.output(text);
            Ok(())
        },
    )
    .unwrap();
    let work = |text: &'static str| {
        let workflow = only(&echo);
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let run = async { soon(workflow.run(text.to_owned()).into_future()).await };
            runtime.block_on(run).unwrap().outputs::<String>()
        })
    };
    let (one, two) = (work("one"), work("two"));
    assert_eq!(one.join().unwrap(), ["one"]);
    assert_eq!(two.join().unwrap(), ["two"]);
}

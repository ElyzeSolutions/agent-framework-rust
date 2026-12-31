//! .NET: `WorkflowRunActivityStopTests.cs`. A span that never ends never reaches a store.

use agent_framework_core::StopToken;
use agent_framework_testkit::Recorder;
use agent_framework_workflows::{Context, Executor, WorkflowBuilder};
use futures_util::StreamExt as _;

use super::helpers::done;
use super::observability_tests::both;

#[track_caller]
fn assert_all_closed(recorder: &Recorder) {
    let open = recorder.spans().into_iter().filter(|span| !span.is_closed);
    let open: Vec<String> = open.map(|span| span.name).collect();
    assert!(open.is_empty(), "{open:?}");
}

#[tokio::test]
async fn workflow_run_activity_is_stopped_lockstep_interrupted_enumeration_async() {
    for reason in ["early disposal", "cancellation", "consumer failure"] {
        let recorder = Recorder::start();
        let workflow = both(&recorder).name("stopped").build().unwrap();
        let stop = StopToken::new();
        let run = workflow.run("Hello, World!".to_owned()).stop(&stop);
        let mut stream = run.stream();
        let read = async {
            stream.next().await.unwrap().unwrap();
            assert!(!recorder.span("invoke_workflow").is_closed);
            match reason {
                "cancellation" => {
                    stop.stop("The caller stops.");
                    let next = stream.next().await;
                    assert!(next.is_none_or(|event| event.is_err()));
                    Ok(())
                }
                "consumer failure" => Err("Consumer failed."),
                _ => Ok(()),
            }
        };
        assert_eq!(read.await.is_err(), reason == "consumer failure");
        drop(stream);
        assert!(!recorder.span("invoke_workflow stopped").is_error());
        assert_all_closed(&recorder);
        assert!(tracing::Span::current().is_none());
        // The workflow is free for the next run.
        done(workflow.run("Hello, World!".to_owned())).await;
    }
}

#[tokio::test]
async fn workflow_run_activity_is_stopped_lockstep_executor_failure_async() {
    let recorder = Recorder::start();
    let fails = |_: String, _: Context| async { Err("Executor failed.".into()) };
    let executor = Executor::function("FailingExecutor", fails).unwrap();
    let build = WorkflowBuilder::new(&executor).name("failing_workflow");
    let build = build.telemetry(recorder.telemetry(&[]).unwrap());
    let run = build.build().unwrap().run("Hello, World!".to_owned());
    let error = super::helpers::tried(run).await.unwrap_err();
    assert!(error.to_string().contains("Executor failed."));
    assert!(recorder.span("invoke_workflow failing_workflow").is_error());
    assert_all_closed(&recorder);
    assert!(tracing::Span::current().is_none());
}

#[tokio::test]
async fn workflow_run_activity_is_stopped_streaming_off_thread_multi_turn_async() {
    let recorder = Recorder::start();
    let workflow = both(&recorder).name("two_turns").build().unwrap();
    for (turn, input) in ["Hello, World!", "Second turn!"].into_iter().enumerate() {
        workflow
            .run(input.to_owned())
            .stream()
            .finish()
            .await
            .unwrap();
        let spans = recorder.spans().into_iter();
        let runs: Vec<_> = spans
            .filter(|span| span.name == "invoke_workflow two_turns")
            .collect();
        assert_eq!(runs.len(), turn + 1);
        assert!(runs.iter().all(|run| run.is_closed && run.is_first()));
    }
}

#[tokio::test]
async fn all_activities_are_stopped_after_workflow_completion_async() {
    let recorder = Recorder::start();
    let workflow = both(&recorder).build().unwrap();
    done(workflow.run("Hello, World!".to_owned())).await;
    assert!(!recorder.spans().is_empty());
    assert_all_closed(&recorder);
}

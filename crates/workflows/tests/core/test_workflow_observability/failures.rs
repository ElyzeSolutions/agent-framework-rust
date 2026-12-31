//! What a run that fails tells.

use agent_framework_testkit::Recorder;
use agent_framework_workflows::{
    ErrorDetails, FunctionWorkflow, RunContext, Step, WorkflowBuilder, WorkflowEvent,
};

use super::{failing, run_span};
use crate::helpers::{read, soon};
use crate::traces::{SECRET, assert_failed, event_value, events, telemetry};

#[track_caller]
fn assert_details(details: &ErrorDetails, sensitive: bool) {
    assert!(!details.error_type.contains(SECRET));
    if sensitive {
        assert!(details.message.contains(SECRET));
        assert!(details.traceback.as_ref().unwrap().contains(SECRET));
    } else {
        assert_eq!(details.message, details.error_type);
        assert_eq!(details.traceback, None);
    }
}

/// The run and one executor of it failed.
#[track_caller]
fn assert_failures(events: &[WorkflowEvent], sensitive: bool) {
    let details = |event: &WorkflowEvent| match event {
        WorkflowEvent::Failed { details } => Some((true, details.clone())),
        WorkflowEvent::ExecutorFailed { details, .. } => Some((false, details.clone())),
        _ => None,
    };
    let mut found: Vec<_> = events.iter().filter_map(details).collect();
    found.sort_by_key(|(is_run, _)| *is_run);
    let [(false, executor), (true, run)] = &found[..] else {
        panic!("two failures: {found:?}")
    };
    assert_details(executor, sensitive);
    assert_details(run, sensitive);
}

#[track_caller]
fn assert_failed_run(recorder: &Recorder, sensitive: bool) {
    let run = run_span(recorder);
    assert_eq!(
        events(recorder, &run),
        ["workflow.started", "workflow.error"]
    );
    assert_failed(recorder, &run, "Other", sensitive);
    let kind = event_value(recorder, "workflow.error", "error.type");
    assert_eq!(kind.as_deref(), Some("Other"));
    let text = event_value(recorder, "workflow.error", "error.message");
    assert_eq!(text.is_some_and(|text| text.contains(SECRET)), sensitive);
    assert_eq!(recorder.everything().contains(SECRET), sensitive);
}

#[tokio::test]
async fn test_workflow_error_handling_in_tracing() {
    for sensitive in [true, false] {
        let recorder = Recorder::start();
        let build = WorkflowBuilder::new(failing());
        let build = build.telemetry(telemetry(&recorder, sensitive));
        let workflow = build.build().unwrap();
        let stream = workflow.run("test input".to_owned()).stream();
        let (events, error) = soon(read(stream)).await;
        assert!(error.unwrap().to_string().contains("Test error"));
        assert_failures(&events, sensitive);
        assert_failed_run(&recorder, sensitive);
        let executor = recorder.span("executor.process failing_executor");
        assert_failed(&recorder, &executor, "Other", sensitive);
    }
}

#[tokio::test]
async fn test_functional_workflow_error_respects_sensitive_data() {
    for sensitive in [true, false] {
        let recorder = Recorder::start();
        let step = Step::new("failing_step", |text: String, _| async move {
            Err::<(), _>(format!("Functional workflow failed: {text}").into())
        });
        let function = move |text: String, run: RunContext| {
            let step = step.clone();
            async move { run.step(&step, text).await }
        };
        let build = FunctionWorkflow::builder("failing_workflow", function);
        let workflow = build.telemetry(telemetry(&recorder, sensitive)).build();
        let stream = workflow.run(SECRET.to_owned()).stream();
        let (events, error) = soon(read(stream)).await;
        let text = error.unwrap().to_string();
        assert!(text.contains("Functional workflow failed"));
        assert_failures(&events, sensitive);
        assert_failed_run(&recorder, sensitive);
        let run = run_span(&recorder);
        assert_eq!(run.name, "invoke_workflow failing_workflow");
    }
}

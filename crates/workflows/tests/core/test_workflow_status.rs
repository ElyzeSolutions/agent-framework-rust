use agent_framework_workflows::{
    Context, Executor, RunState, Workflow, WorkflowBuilder, WorkflowEvent,
};
use futures_util::StreamExt as _;

use crate::helpers::{output_executor, read, states};

fn passthrough() -> Workflow {
    let one = output_executor("p");
    WorkflowBuilder::new(&one)
        .output_from([&one])
        .build()
        .unwrap()
}

fn approval() -> Workflow {
    let one = Executor::builder("approval")
        .on(|prompt: String, ctx: Context<String, String>| async move {
            ctx.ask::<String, bool>(prompt);
            Ok(())
        })
        .on_answer(
            |_: String, approved: bool, ctx: Context<String, String>| async move {
                ctx.output(format!("approved={approved}"));
                Ok(())
            },
        )
        .build()
        .unwrap();
    WorkflowBuilder::new(&one)
        .output_from([&one])
        .build()
        .unwrap()
}

#[tokio::test]
async fn test_status_default_is_idle_before_first_run() {
    assert_eq!(passthrough().status(), RunState::Idle);
}

#[tokio::test]
async fn test_status_is_idle_after_successful_run() {
    let workflow = passthrough();
    workflow.run("hello".to_owned()).await.unwrap();
    assert_eq!(workflow.status(), RunState::Idle);
}

#[tokio::test]
async fn test_status_is_failed_after_failure() {
    let failing = Executor::function("f", |_: i64, _: Context| async { Err("boom".into()) });
    let workflow = WorkflowBuilder::new(failing.unwrap()).build().unwrap();
    let error = workflow.run(0_i64).await.unwrap_err();
    assert!(error.to_string().contains("boom"));
    assert_eq!(workflow.status(), RunState::Failed);
}

#[tokio::test]
async fn test_status_transitions_during_streaming_run() {
    let workflow = passthrough();
    let mut stream = workflow.run("hi".to_owned()).stream();
    let mut observed = Vec::new();
    while let Some(event) = stream.next().await {
        if let WorkflowEvent::Status { state } = event.unwrap() {
            assert_eq!(workflow.status(), state);
            observed.push(state);
        }
    }
    assert_eq!(observed, [RunState::InProgress, RunState::Idle]);
    assert_eq!(workflow.status(), RunState::Idle);
}

#[tokio::test]
async fn test_status_idle_with_pending_requests_then_resolves_to_idle() {
    let workflow = approval();
    let result = workflow.run("please approve".to_owned()).await.unwrap();
    let id = result.requests()[0].request_id.clone();
    assert_eq!(workflow.status(), RunState::IdleWithPendingRequests);
    let result = workflow.resume().answer(id, true).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["approved=true"]);
    assert_eq!(workflow.status(), RunState::Idle);
}

#[tokio::test]
async fn test_status_in_progress_pending_requests_observed_mid_run() {
    let workflow = approval();
    let (events, _) = read(workflow.run("please approve".to_owned()).stream()).await;
    let expected = [
        RunState::InProgress,
        RunState::InProgressPendingRequests,
        RunState::IdleWithPendingRequests,
    ];
    assert_eq!(states(&events), expected);
    assert_eq!(workflow.status(), RunState::IdleWithPendingRequests);
}

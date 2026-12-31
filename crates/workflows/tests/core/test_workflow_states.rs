use agent_framework_workflows::{
    Context, EventOrigin, Executor, RunState, RunnerContext, Workflow, WorkflowBuilder,
    WorkflowEvent,
};

use crate::helpers::{execute, named, output_executor, place, read, states};

fn failing(id: &str) -> Executor {
    Executor::function(id, |_: i64, _: Context| async { Err("boom".into()) }).unwrap()
}

fn from_framework(events: &[&WorkflowEvent]) -> bool {
    let origins = |event: &&WorkflowEvent| event.origin() == EventOrigin::Framework;
    !events.is_empty() && events.iter().all(origins)
}

/// The run fails, and the events tell in this order who failed.
async fn check_failure(workflow: Workflow, executor: &str) {
    let (events, error) = read(workflow.run(0_i64).stream()).await;
    assert!(error.unwrap().to_string().contains("boom"));
    let failed = named(&events, "executor_failed");
    assert_eq!(failed[0].executor_id(), Some(executor));
    assert!(from_framework(&failed));
    assert!(from_framework(&named(&events, "failed")));
    assert!(from_framework(&named(&events, "status")));
    assert_eq!(states(&events).last(), Some(&RunState::Failed));
    assert!(place(&events, "executor_failed") < place(&events, "failed"));
}

#[tokio::test]
async fn test_executor_failed_and_workflow_failed_events_streaming() {
    let workflow = WorkflowBuilder::new(failing("f")).build().unwrap();
    check_failure(workflow, "f").await;
}

#[tokio::test]
async fn test_executor_failed_event_emitted_on_direct_execute() {
    let context = RunnerContext::new();
    let result = execute(&failing("f"), 0_i64, &context).await;
    assert!(result.unwrap_err().to_string().contains("boom"));
    let events = context.take_events();
    assert!(from_framework(&named(&events, "executor_failed")));
}

#[tokio::test]
async fn test_executor_failed_event_from_second_executor_in_chain() {
    let pass = Executor::function("passthrough", |number: i64, ctx: Context<i64>| async move {
        ctx.send(number);
        Ok(())
    })
    .unwrap();
    let build = WorkflowBuilder::new(&pass).edge(&pass, failing("failing"));
    check_failure(build.build().unwrap(), "failing").await;
}

fn asking() -> Workflow {
    let simple = Executor::function("simple", |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    })
    .unwrap();
    let requester = Executor::function("req", |_: String, ctx: Context| async move {
        ctx.ask::<String, String>("Mock request data".to_owned());
        Ok(())
    });
    let build = WorkflowBuilder::new(&simple).edge(&simple, requester.unwrap());
    build.build().unwrap()
}

fn completing() -> Workflow {
    WorkflowBuilder::new(output_executor("c")).build().unwrap()
}

const ASKED: [RunState; 3] = [
    RunState::InProgress,
    RunState::InProgressPendingRequests,
    RunState::IdleWithPendingRequests,
];

#[tokio::test]
async fn test_idle_with_pending_requests_status_streaming() {
    let (events, error) = read(asking().run("start".to_owned()).stream()).await;
    assert!(error.is_none());
    assert_eq!(named(&events, "request_info").len(), 1);
    assert_eq!(states(&events), ASKED);
}

#[tokio::test]
async fn test_completed_status_streaming() {
    let (events, _) = read(completing().run("ok".to_owned()).stream()).await;
    assert_eq!(states(&events).last(), Some(&RunState::Idle));
    assert!(from_framework(&named(&events, "status")));
}

#[tokio::test]
async fn test_started_and_completed_event_origins() {
    let (events, _) = read(completing().run("payload".to_owned()).stream()).await;
    assert!(from_framework(&named(&events, "started")));
    assert!(from_framework(&named(&events, "status")));
    assert_eq!(place(&events, "started"), 0);
}

#[tokio::test]
async fn test_non_streaming_final_state_helpers() {
    let result = completing().run("done".to_owned()).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
    let result = asking().run("start".to_owned()).await.unwrap();
    let state = RunState::IdleWithPendingRequests;
    assert_eq!(result.final_state(), Some(state));
}

#[tokio::test]
async fn test_run_includes_status_events_completed() {
    let result = completing().run("ok".to_owned()).await.unwrap();
    assert_eq!(result.states().last(), Some(&RunState::Idle));
}

#[tokio::test]
async fn test_run_includes_status_events_idle_with_requests() {
    let result = asking().run("start".to_owned()).await.unwrap();
    assert_eq!(result.states(), ASKED);
}

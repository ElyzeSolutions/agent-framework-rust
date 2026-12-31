//! Checkpoints belong to the thread and to the scope that made them, also after a restart.

use std::sync::Arc;

use agent_framework_ag_ui::{AgUiWorkflow, Endpoint};
use agent_framework_workflows::{
    CheckpointStorage as _, InMemoryCheckpointStorage, Workflow, WorkflowBuilder,
    WorkflowCheckpoint,
};

use super::{by_tenant, choose, has_booked, is_not_found, reported};
use crate::support::workflow::{
    Dict, Open, alone, dict, flight_choice, from_checkpoint, owner, starts, storage, texts,
};
use crate::support::*;

type Storage = Arc<InMemoryCheckpointStorage>;

/// The workflow has the same name after each start, as in a real program.
fn flights() -> Workflow {
    let executor = flight_choice().build().unwrap();
    let workflow = WorkflowBuilder::new(&executor).name("flights");
    workflow.build().unwrap()
}

/// An endpoint after a start of the program.
fn started(storage: &Storage) -> Endpoint {
    endpoint(
        AgUiWorkflow::new(flights()).checkpoints(Arc::<InMemoryCheckpointStorage>::clone(storage)),
    )
}

/// The same, but the storage is in the workflow.
fn started_inside(storage: &Storage) -> Endpoint {
    let executor = flight_choice().build().unwrap();
    let workflow = WorkflowBuilder::new(&executor).name("flights");
    let workflow = workflow
        .checkpoints(Arc::<InMemoryCheckpointStorage>::clone(storage))
        .build()
        .unwrap();
    endpoint(AgUiWorkflow::new(workflow))
}

/// The person books a flight in this thread, or in one that the client does not name. The run waits then.
async fn pause(endpoint: &Endpoint, thread: Option<&str>) -> Value {
    let mut input = user("Book me a flight");
    if let Some(thread) = thread {
        input["threadId"] = json!(thread);
    }
    let events = ask_endpoint(endpoint, &input).await;
    no_error(&events);
    events
}

/// All checkpoints, the oldest first.
async fn all(storage: &Storage) -> Vec<WorkflowCheckpoint> {
    let mut all = storage.list("flights").await.unwrap();
    all.sort_by(|one, two| one.timestamp.cmp(&two.timestamp));
    all
}

/// The newest checkpoint with an open question.
async fn waiting(storage: &Storage) -> WorkflowCheckpoint {
    workflow::waiting(storage, "flights").await
}

/// The choice KLM from a checkpoint.
fn resume(thread: Option<&str>, checkpoint: &WorkflowCheckpoint) -> Value {
    let input = json!({"messages": [], "resume": [choose("KLM")]});
    at(thread, input, checkpoint)
}

fn at(thread: Option<&str>, input: Value, checkpoint: &WorkflowCheckpoint) -> Value {
    let mut input = from_checkpoint(input, &json!(checkpoint.checkpoint_id));
    if let Some(thread) = thread {
        input["threadId"] = json!(thread);
    }
    input
}

#[tokio::test]
async fn test_owned_checkpoint_storage_stamps_owner_without_pending_events() {
    let storage = storage();
    pause(&started(&storage), Some("thread-1")).await;
    let all = all(&storage).await;
    assert!(
        all.iter()
            .any(|one| one.pending_request_info_events.is_empty())
    );
    for checkpoint in &all {
        let expected = json!({"snapshot_scope": SCOPE, "thread_id": "thread-1"});
        assert_eq!(owner(checkpoint), expected);
    }
}

#[tokio::test]
async fn test_owned_checkpoint_storage_accepts_generated_thread_alias_only_within_scope() {
    fn start(storage: &Storage) -> Endpoint {
        by_tenant(
            AgUiWorkflow::new(flights())
                .checkpoints(Arc::<InMemoryCheckpointStorage>::clone(storage)),
        )
    }
    let made_here = storage();
    let of = |tenant: &str, input: Value| {
        let mut input = input;
        input["forwarded_props"]["tenant"] = json!(tenant);
        input
    };
    let first = of("scope-1", user("Book me a flight"));
    let made = text(&reported(&ask_endpoint(&start(&made_here), &first).await));
    let checkpoint = waiting(&made_here).await;
    for (tenant, thread) in [("scope-1", "other-thread"), ("scope-2", made.as_str())] {
        let input = of(tenant, resume(Some(thread), &checkpoint));
        is_not_found(&ask_endpoint(&start(&made_here), &input).await);
    }
    for thread in [None, Some(made.as_str())] {
        let input = of("scope-1", resume(thread, &checkpoint));
        has_booked(&ask_endpoint(&start(&made_here), &input).await, "KLM");
    }

    // The client named this thread, so a request without a thread does not get it.
    let named_here = storage();
    let named = joined(&[first, json!({"threadId": "supplied-1"})]);
    no_error(&ask_endpoint(&start(&named_here), &named).await);
    let input = of("scope-1", resume(None, &waiting(&named_here).await));
    is_not_found(&ask_endpoint(&start(&named_here), &input).await);
}

#[tokio::test]
async fn test_owned_checkpoint_storage_filters_and_rejects_foreign_checkpoints() {
    let storage = storage();
    pause(&started(&storage), Some("thread-1")).await;
    let first = waiting(&storage).await;
    pause(&started(&storage), Some("thread-2")).await;
    let second = waiting(&storage).await;
    assert_ne!(first.checkpoint_id, second.checkpoint_id);
    for (thread, checkpoint) in [("thread-1", &second), ("thread-2", &first)] {
        let input = resume(Some(thread), checkpoint);
        is_not_found(&ask_endpoint(&started(&storage), &input).await);
    }
    // Nothing was deleted, and each one has its own.
    for (thread, checkpoint) in [("thread-1", &first), ("thread-2", &second)] {
        let input = resume(Some(thread), checkpoint);
        has_booked(&ask_endpoint(&started(&storage), &input).await, "KLM");
    }
}

#[tokio::test]
async fn test_endpoint_workflow_checkpoint_resume_rejects_foreign_clean_checkpoint() {
    let storage = storage();
    pause(&started(&storage), Some("victim-thread")).await;
    let all = all(&storage).await;
    let mut clean = all
        .iter()
        .filter(|one| one.pending_request_info_events.is_empty());
    let clean = clean.next().expect("a checkpoint without a question");
    assert!(owner(clean).is_object());
    let input = at(Some("attacker-thread"), json!({"messages": []}), clean);
    is_not_found(&ask_endpoint(&started(&storage), &input).await);
}

#[tokio::test]
async fn test_endpoint_workflow_checkpoint_resume_rejects_threaded_resume_after_restart() {
    let storage = storage();
    pause(&started(&storage), Some("victim-thread")).await;
    let input = resume(Some("attacker-thread"), &waiting(&storage).await);
    is_not_found(&ask_endpoint(&started(&storage), &input).await);
}

#[tokio::test]
async fn test_endpoint_workflow_checkpoint_resume_same_owner_after_restart() {
    let storage = storage();
    pause(&started(&storage), Some("victim-thread")).await;
    let input = resume(Some("victim-thread"), &waiting(&storage).await);
    has_booked(&ask_endpoint(&started(&storage), &input).await, "KLM");
}

#[tokio::test]
async fn test_endpoint_workflow_checkpoint_cancellation_survives_cold_restore() {
    fn start(storage: &Storage) -> Endpoint {
        let executor = starts("batch-approval", |ctx| async move {
            for (id, order) in [("approval-1", "order-1"), ("approval-2", "order-2")] {
                let question = dict(&json!({"order_id": order}));
                ctx.ask_with_id::<_, Dict>(id, question);
            }
            Ok(())
        });
        let approve = |question: Dict, answer: Dict, ctx: Open| async move {
            assert_eq!(answer, dict(&json!({"approved": true})));
            ctx.output(format!("Approved {}", text(&question["order_id"])));
            Ok(())
        };
        let executor = executor.on_answer(approve).build().unwrap();
        let workflow = WorkflowBuilder::new(&executor).name("flights");
        endpoint(
            AgUiWorkflow::new(workflow.build().unwrap())
                .checkpoints(Arc::<InMemoryCheckpointStorage>::clone(storage)),
        )
    }
    let storage = storage();
    pause(&start(&storage), Some("owner-thread")).await;
    let answers = [cancel("approval-1"), agree("approval-2")];
    let input = json!({"messages": [], "resume": answers});
    let input = at(Some("owner-thread"), input, &waiting(&storage).await);
    let events = ask_endpoint(&start(&storage), &input).await;
    no_error(&events);
    is_over(&events);
    assert_eq!(texts(&events), "Approved order-2");
}

#[tokio::test]
async fn test_endpoint_workflow_checkpoint_resume_uses_checkpoint_owner_not_live_reused_id() {
    let storage = storage();
    pause(&started(&storage), Some("tenant-a-thread")).await;
    let checkpoint = waiting(&storage).await;
    let second = started(&storage);
    pause(&second, Some("tenant-b-thread")).await;
    let input = resume(Some("tenant-b-thread"), &checkpoint);
    is_not_found(&ask_endpoint(&second, &input).await);
}

#[tokio::test]
async fn test_endpoint_builder_checkpoint_storage_rejects_different_thread_after_restart() {
    let storage = storage();
    pause(&started_inside(&storage), Some("victim-thread")).await;
    let checkpoint = waiting(&storage).await;
    let expected = json!({"snapshot_scope": SCOPE, "thread_id": "victim-thread"});
    assert_eq!(owner(&checkpoint), expected);
    let input = resume(Some("attacker-thread"), &checkpoint);
    is_not_found(&ask_endpoint(&started_inside(&storage), &input).await);
}

#[tokio::test]
async fn test_endpoint_builder_checkpoint_storage_ignores_stale_runtime_owner() {
    // The same instance served another thread before.
    let storage = storage();
    let endpoint = started_inside(&storage);
    pause(&endpoint, Some("stale-thread")).await;
    let cancelled =
        json!({"threadId": "stale-thread", "messages": [], "resume": [cancel("flight-choice")]});
    no_error(&ask_endpoint(&endpoint, &cancelled).await);
    pause(&endpoint, Some("current-thread")).await;
    let expected = json!({"snapshot_scope": SCOPE, "thread_id": "current-thread"});
    assert_eq!(owner(&waiting(&storage).await), expected);
}

#[tokio::test]
async fn test_endpoint_workflow_checkpoint_resume_with_reported_thread_id() {
    let storage = storage();
    let thread = reported(&pause(&started(&storage), None).await);
    let checkpoint = waiting(&storage).await;
    let expected =
        json!({"snapshot_scope": SCOPE, "thread_id": null, "generated_thread_id": thread});
    assert_eq!(owner(&checkpoint), expected);

    let second = started(&storage);
    let other = resume(Some("other-thread"), &checkpoint);
    is_not_found(&ask_endpoint(&second, &other).await);
    let own = resume(thread.as_str(), &checkpoint);
    has_booked(&ask_endpoint(&second, &own).await, "KLM");
}

#[tokio::test]
async fn test_endpoint_workflow_checkpoint_resume_without_thread_remains_supported() {
    let storage = storage();
    pause(&started(&storage), None).await;
    let input = resume(None, &waiting(&storage).await);
    has_booked(&ask_endpoint(&started(&storage), &input).await, "KLM");
}

#[tokio::test]
async fn test_endpoint_workflow_checkpoint_load_failure_emits_protocol_error() {
    let source = AgUiWorkflow::new(alone(flight_choice())).checkpoints(storage());
    let talk = Talk::new(source, "thread-1");
    let props = json!({"checkpointId": "missing-checkpoint"});
    let input = json!({"messages": [], "forwardedProps": props});
    let events = talk.send(&input).await;
    exactly(&events, &["RUN_STARTED", "RUN_ERROR"]);
    assert_eq!(events[1]["code"], "WORKFLOW_CHECKPOINT_LOAD_FAILED");
    assert!(has(&events[1]["message"], "missing-checkpoint"));
}

#[tokio::test]
async fn test_endpoint_workflow_factory_checkpoint_resume_rejects_different_thread_after_restart() {
    fn start(storage: &Storage) -> Endpoint {
        let source = AgUiWorkflow::per_thread(|_| Ok(flights()));
        endpoint(source.checkpoints(Arc::<InMemoryCheckpointStorage>::clone(storage)))
    }
    let storage = storage();
    pause(&start(&storage), Some("victim-thread")).await;
    let input = resume(Some("attacker-thread"), &waiting(&storage).await);
    is_not_found(&ask_endpoint(&start(&storage), &input).await);
}

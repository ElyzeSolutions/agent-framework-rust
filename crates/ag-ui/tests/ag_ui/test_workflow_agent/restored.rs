//! A question that comes back from a checkpoint, and who may answer it then.

use agent_framework_ag_ui::AgUiWorkflow;
use agent_framework_workflows::InMemoryCheckpointStorage;
use std::sync::Arc;

use super::{By, NOBODY, OWNER, Storage, choice, choice_in, choices, is_not_found, reported};
use crate::support::workflow::{from_checkpoint, owner, storage, waiting};
use crate::support::*;

const HERE: By = By(Some("scope-a"), None);
const ELSEWHERE: By = By(Some("scope-b"), None);

/// The program after a start.
fn started(handled: &Ran, storage: &Storage) -> AgUiWorkflow {
    AgUiWorkflow::new(choices(handled))
        .checkpoints(Arc::<InMemoryCheckpointStorage>::clone(storage))
}

/// This request from the newest checkpoint with a question.
async fn from_newest(input: Value, storage: &Storage) -> Value {
    let checkpoint = waiting(storage, "workflow").await;
    from_checkpoint(input, &json!(checkpoint.checkpoint_id))
}

#[tokio::test]
async fn test_workflow_wrapper_empty_thread_ids_own_checkpoints_like_omitted() {
    for name in ["thread_id", "threadId"] {
        let (handled, storage) = (Ran::new(), storage());
        let input = joined(&[user("start"), json!({name: ""})]);
        no_error(&NOBODY.send(&started(&handled, &storage), &input).await);
        let checkpoint = waiting(&storage, "workflow").await;
        assert_eq!(owner(&checkpoint)["thread_id"], json!(null));
        let input = from_newest(choice(), &storage).await;
        no_error(&NOBODY.send(&started(&handled, &storage), &input).await);
        assert_eq!(handled.all(), ["a"]);
    }
}

#[tokio::test]
async fn test_workflow_wrapper_factory_restore_then_continue_with_reported_thread_id() {
    let (handled, storage) = (Ran::new(), storage());
    let log = handled.clone();
    let runner = AgUiWorkflow::per_thread(move |_| Ok(choices(&log)));
    let runner = runner.checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage));
    HERE.start(&runner).await;
    let restore = from_newest(json!({"messages": []}), &storage).await;
    let thread = reported(&HERE.send(&runner, &restore).await);

    is_not_found(&ELSEWHERE.send(&runner, &choice_in(&thread)).await);
    is_not_found(&HERE.send(&runner, &choice_in("thread-b")).await);
    assert_eq!(handled.all(), [""; 0]);
    no_error(&HERE.send(&runner, &choice_in(&thread)).await);
    assert_eq!(handled.all(), ["a"]);
}

#[tokio::test]
async fn test_workflow_wrapper_workflow_restore_then_continue_with_reported_thread_id() {
    let (handled, storage) = (Ran::new(), storage());
    HERE.start(&started(&handled, &storage)).await;
    let second = started(&handled, &storage);
    let restore = from_newest(json!({"messages": []}), &storage).await;
    let thread = reported(&HERE.send(&second, &restore).await);
    is_not_found(&ELSEWHERE.send(&second, &choice_in(&thread)).await);
    assert_eq!(handled.all(), [""; 0]);
    no_error(&HERE.send(&second, &choice_in(&thread)).await);
    assert_eq!(handled.all(), ["a"]);
}

#[tokio::test]
async fn test_workflow_wrapper_factory_restore_and_continuation_require_owning_thread() {
    let (handled, storage) = (Ran::new(), storage());
    let other = By(Some("scope-b"), Some("thread-b"));
    no_error(&other.start(&started(&handled, &storage)).await);
    let restore = from_newest(json!({"messages": []}), &storage).await;

    let shared = choices(&handled);
    let runner = AgUiWorkflow::per_thread(move |_| Ok(shared.clone()));
    let runner = runner.checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage));
    no_error(&OWNER.start(&runner).await);
    is_not_found(&other.choose(&runner).await);
    // The load would throw away the question of the other thread.
    let events = other.send(&runner, &restore).await;
    assert_eq!(codes(&events), json!(["WORKFLOW_RESUME_REQUIRED"]));
    assert_eq!(handled.all(), [""; 0]);
    no_error(&OWNER.choose(&runner).await);
}

#[tokio::test]
async fn test_workflow_wrapper_checkpoint_resumes_with_reported_or_omitted_thread_id() {
    let (handled, storage) = (Ran::new(), storage());
    let start = || started(&handled, &storage);
    let thread = reported(&HERE.start(&start()).await);
    let expected = json!({
        "snapshot_scope": "scope-a",
        "thread_id": null,
        "generated_thread_id": thread,
    });
    let checkpoint = waiting(&storage, "workflow").await;
    assert_eq!(owner(&checkpoint), expected);
    let from = |input: Value| from_checkpoint(input, &json!(checkpoint.checkpoint_id));

    let other = from(choice_in("other-thread"));
    is_not_found(&HERE.send(&start(), &other).await);
    let own = from(choice_in(&thread));
    is_not_found(&ELSEWHERE.send(&start(), &own).await);
    assert_eq!(handled.all(), [""; 0]);

    no_error(&HERE.send(&start(), &own).await);
    assert_eq!(handled.all(), ["a"]);
    no_error(&HERE.send(&start(), &from(choice())).await);
    assert_eq!(handled.all(), ["a", "a"]);
}

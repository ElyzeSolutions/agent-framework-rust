//! Checkpoints.

use std::sync::Arc;

use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_orchestrations::MagenticBuilder;
use agent_framework_testkit::{ScriptedAgent, in_time};
use agent_framework_workflows::{CheckpointStorage, InMemoryCheckpointStorage};

use super::plan_review::review;
use super::{FakeManager, team};
use crate::common::{outputs, pairs, streamed};
use crate::helpers::{TempFolder, checkpoints};

fn memory() -> Arc<dyn CheckpointStorage> {
    Arc::new(InMemoryCheckpointStorage::new())
}

fn with_agent(name: &str, storage: &Arc<dyn CheckpointStorage>) -> MagenticBuilder {
    MagenticBuilder::new([ScriptedAgent::saying(name, "thread-ok")])
        .manager(FakeManager::once)
        .checkpoints(Arc::clone(storage))
}

#[tokio::test]
async fn test_magentic_checkpoint_resume_round_trip() {
    let storage = memory();
    let build = |manager: &FakeManager| {
        team(manager)
            .plan_review(true)
            .checkpoints(Arc::clone(&storage))
    };
    let first = build(&FakeManager::satisfied()).build().unwrap();
    assert_eq!(first.name(), "Magentic");
    streamed(first.run("checkpoint task".to_owned())).await;
    let last = checkpoints(&*storage, "Magentic").await.pop().unwrap();

    let manager = FakeManager::satisfied();
    let second = build(&manager).build().unwrap();
    let events = streamed(second.resume().checkpoint(&*last)).await;
    let (request, question) = review(&events);
    let answered = second
        .resume()
        .answer(&*request.request_id, question.approve());
    let events = streamed(answered).await;
    let expected = pairs(&[("magentic_orchestrator", "FINAL")]);
    assert_eq!(outputs(&events), expected);
    let seen = manager.seen.lock().unwrap();
    let history = &seen.looks[0].chat_history;
    assert_eq!(history.len(), 2);
    assert_eq!(history.last(), Some(&question.plan));
    assert_eq!(seen.looks[0].task, "checkpoint task");
}

#[tokio::test]
async fn test_magentic_checkpoint_resume_inner_loop_superstep() {
    let storage = memory();
    let workflow = with_agent("agentA", &storage).build().unwrap();
    streamed(workflow.run("inner-loop task".to_owned())).await;
    // The first checkpoints come after the input, the manager and the participant.
    let all = checkpoints(&*storage, "Magentic").await;
    let again = with_agent("agentA", &storage).build().unwrap();
    let events = streamed(again.resume().checkpoint(&*all[1])).await;
    let expected = pairs(&[("magentic_orchestrator", "FINAL")]);
    assert_eq!(outputs(&events), expected);
}

/// Python gives the last output again. Here a run from the last checkpoint has nothing left to do.
#[tokio::test]
async fn test_magentic_checkpoint_resume_from_saved_state() {
    let storage = memory();
    let workflow = with_agent("agentA", &storage).build().unwrap();
    streamed(workflow.run("checkpoint resume task".to_owned())).await;
    let mut all = checkpoints(&*storage, "Magentic").await;
    all.pop();
    let before_the_end = all.pop().unwrap();
    let again = with_agent("agentA", &storage).build().unwrap();
    let events = streamed(again.resume().checkpoint(&*before_the_end)).await;
    assert_eq!(outputs(&events).len(), 1);
}

#[tokio::test]
async fn test_magentic_checkpoint_resume_rejects_participant_renames() {
    let storage = memory();
    let build = |name| with_agent(name, &storage).plan_review(true).build();
    let events = streamed(build("agentA").unwrap().run("task".to_owned())).await;
    review(&events);
    let last = checkpoints(&*storage, "Magentic").await.pop().unwrap();
    let renamed = build("renamedAgent").unwrap();
    let error = in_time(renamed.resume().checkpoint(&*last)).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    assert!(error.to_string().contains("Workflow graph has changed"));
}

#[tokio::test]
async fn test_magentic_checkpoint_runtime_only() {
    let storage = memory();
    let workflow = team(&FakeManager::satisfied()).max_rounds(10).build();
    let run = workflow.unwrap().run("runtime checkpoint test".to_owned());
    let events = streamed(run.storage(Arc::clone(&storage))).await;
    assert_eq!(outputs(&events).len(), 1);
    assert_ne!(checkpoints(&*storage, "Magentic").await.len(), 0);
}

#[tokio::test]
async fn test_magentic_checkpoint_runtime_overrides_buildtime() {
    let folders = (TempFolder::new(), TempFolder::new());
    let (of_build, of_run) = (folders.0.storage(), folders.1.storage());
    let builder = team(&FakeManager::satisfied()).checkpoints(Arc::clone(&of_build));
    let run = builder.build().unwrap().run("override test".to_owned());
    let events = streamed(run.storage(Arc::clone(&of_run))).await;
    assert_eq!(outputs(&events).len(), 1);
    assert_ne!(checkpoints(&*of_run, "Magentic").await.len(), 0);
    assert_eq!(checkpoints(&*of_build, "Magentic").await.len(), 0);
}

#[tokio::test]
async fn test_magentic_checkpoint_restore_no_duplicate_history() {
    let storage = memory();
    let manager = FakeManager::satisfied();
    let workflow = team(&manager).checkpoints(Arc::clone(&storage)).build();
    streamed(workflow.unwrap().run(vec![Message::user("task_msg")])).await;
    let last = checkpoints(&*storage, "Magentic").await.pop().unwrap();
    let saved = storage.load(&last).await.unwrap();
    let saved = serde_json::to_string(&saved).unwrap();
    assert_eq!(saved.matches(r#""text":"task_msg""#).count(), 1, "{saved}");
}

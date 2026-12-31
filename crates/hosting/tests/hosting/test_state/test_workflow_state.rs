//! `TestWorkflowState`
//!
//! Python can keep one workflow for all calls. Here each call gets its own, see `parity/exclusions/python/hosting.toml`.

use agent_framework_hosting::WorkflowState;
use agent_framework_testkit::{ActingAgent, Logs};
use agent_framework_workflows::{AgentExecutor, WorkflowBuilder};
use futures_util::StreamExt as _;
use std::sync::Arc;

use crate::workflows::{echo, messages, text_echo, with_agent};

#[tokio::test]
async fn test_workflow_target_resolved_from_factory() {
    let state = WorkflowState::new("flow", async || text_echo());
    assert_eq!(state.workflow().await.unwrap().name(), "text");
}

#[tokio::test]
async fn test_workflow_builder_returns_fresh_targets_when_cache_disabled() {
    let state = WorkflowState::new("flow", async || text_echo());
    let first = state.workflow().await.unwrap();
    let second = state.workflow().await.unwrap();
    assert_ne!(first.id(), second.id());
}

#[tokio::test]
async fn test_factory_that_creates_executors_gives_each_target_its_own_agent_session() {
    for stream in [false, true] {
        let agent = ActingAgent::saying("response");
        let agent = agent.with_info(|info| info.name = Some("worker".into()));
        let shared = agent.clone();
        let make = move || std::future::ready(with_agent(shared.clone()));
        let state = WorkflowState::new("flow", make);

        let first = state.workflow().await.unwrap();
        let second = state.workflow().await.unwrap();
        for (workflow, text) in [(&first, "FIRST_CALLER"), (&second, "SECOND_CALLER")] {
            let run = workflow.run(messages(text));
            if stream {
                run.stream()
                    .for_each(async |event| drop(event.unwrap()))
                    .await;
            } else {
                run.await.unwrap();
            }
        }

        let start =
            |flow: &agent_framework_workflows::Workflow| flow.graph().executors()[0].clone();
        assert!(!start(&first).is_same(&start(&second)));
        assert_eq!(agent.inputs(), [["FIRST_CALLER"], ["SECOND_CALLER"]]);
        let sessions = agent
            .requests()
            .into_iter()
            .map(|request| request.session.unwrap());
        let runs: Vec<_> = sessions
            .map(|session| session.get::<u64>("runs").unwrap())
            .collect();
        assert_eq!(runs, [Some(1), Some(1)]);
    }
}

/// A function that gives the same executor again.
fn reusing() -> WorkflowState {
    let agent = ActingAgent::saying("response");
    let worker = AgentExecutor::new(Arc::new(agent))
        .id("worker")
        .build()
        .unwrap();
    let make = move || std::future::ready(WorkflowBuilder::new(&worker).name("flow").build());
    WorkflowState::new("flow", make)
}

/// Python lets the second caller read the messages of the first one.
#[tokio::test]
async fn test_builder_target_reuses_the_executors_registered_on_it() {
    let error = reusing().workflow().await.unwrap_err();
    let text = error.to_string();
    assert!(text.contains("two people would share its state"), "{text}");
}

/// Python writes a warning at the second call. Here the first call already fails, and the log says why.
#[tokio::test]
async fn test_warns_when_uncached_builder_reuses_agent_executors() {
    let logs = Logs::start();
    assert!(reusing().workflow().await.is_err());
    let lines = logs.texts();
    let told = lines
        .iter()
        .filter(|line| line.contains("executor of an earlier one"));
    assert_eq!(told.count(), 1, "{lines:?}");
}

#[tokio::test]
async fn test_does_not_warn_without_shared_agent_executors() {
    let logs = Logs::start();
    for make in [echo, text_echo] {
        let state = WorkflowState::new("flow", move || std::future::ready(make()));
        state.workflow().await.unwrap();
        state.workflow().await.unwrap();
    }
    assert_eq!(logs.warnings(), Vec::<String>::new());
}

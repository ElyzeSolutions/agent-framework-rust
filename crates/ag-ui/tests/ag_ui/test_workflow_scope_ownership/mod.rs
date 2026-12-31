//! What a workflow keeps for its agents belongs to the first scope that runs it.

mod claims;
mod isolation;
mod standing;

use std::sync::Arc;

use agent_framework_ag_ui::{A2ui, A2uiAgent, AgUiAgent, AgUiWorkflow, EventSource};
use agent_framework_core::Session;
use agent_framework_testkit::{FakeClient, Reply};
use agent_framework_workflows::{AgentExecutor, WorkflowBuilder};

use crate::support::scopes::*;

#[tokio::test]
async fn test_shared_workflow_serves_only_the_first_authorization_scope() {
    for mode in SCOPES {
        for is_stored in [false, true] {
            for thread in ["thread-a", "thread-b"] {
                let model = Recorded::new();
                let source = stored(AgUiWorkflow::new(model.workflow()), is_stored);
                let app = app(source, mode);
                let first = say_as(&app, "alice", "thread-a", "ALICE_FIRST").await;
                let bob = say_as(&app, "bob", thread, "BOB_ONLY").await;
                let second = say_as(&app, "alice", "thread-a", "ALICE_SECOND").await;
                is_completed(&first);
                is_completed(&second);
                is_conflict(&bob);
                assert_eq!(model.calls(), 2);
                assert!(!model.ever_saw("BOB_ONLY"));
                assert!(model.saw("ALICE_FIRST", 1));
                let sessions = model.sessions();
                assert_eq!(sessions[0], sessions[1]);
            }
        }
    }
}

/// Alice is served, and Bob is not.
async fn serves_only_alice(source: impl EventSource + 'static, mode: Mode, model: &Recorded) {
    let app = app(source, mode);
    let alice = say_as(&app, "alice", "thread-a", "ALICE_ONLY").await;
    let bob = say_as(&app, "bob", "thread-b", "BOB_ONLY").await;
    is_completed(&alice);
    is_conflict(&bob);
    assert_eq!(model.calls(), 1);
    assert!(!model.ever_saw("BOB_ONLY"));
}

#[tokio::test]
async fn test_workflow_factory_result_shared_between_scopes_is_refused() {
    for mode in SCOPES {
        let model = Recorded::new();
        let shared = model.workflow();
        let one_workflow = AgUiWorkflow::per_thread(move |_| Ok(shared.clone()));
        serves_only_alice(one_workflow, mode, &model).await;

        let model = Recorded::new();
        // Two workflows with the same executor.
        let executor = AgentExecutor::new(Arc::new(model.agent())).build().unwrap();
        let one_executor =
            AgUiWorkflow::per_thread(move |_| WorkflowBuilder::new(&executor).build());
        serves_only_alice(one_executor, mode, &model).await;
    }
}

#[tokio::test]
async fn test_factory_that_wraps_a_shared_workflow_agent_is_refused() {
    for mode in SCOPES {
        let model = Recorded::new();
        let shared = model.workflow_agent();
        let source = AgUiWorkflow::per_thread(move |_| Ok(workflow_of(shared.clone())));
        serves_only_alice(source, mode, &model).await;
    }
}

#[tokio::test]
async fn test_workflow_agent_serves_only_the_first_authorization_scope() {
    for mode in SCOPES {
        let model = Recorded::new();
        let app = app(AgUiAgent::new(model.workflow_agent()), mode);
        let first = say_as(&app, "alice", "thread-a", "ALICE_FIRST").await;
        let bob = say_as(&app, "bob", "thread-b", "BOB_ONLY").await;
        let second = say_as(&app, "alice", "thread-a", "ALICE_SECOND").await;
        is_completed(&first);
        is_completed(&second);
        is_conflict(&bob);
        assert_eq!(model.calls(), 2);
        assert!(!model.ever_saw("BOB_ONLY"));
    }
}

#[tokio::test]
async fn test_a2ui_wrapped_workflow_agent_serves_only_the_first_authorization_scope() {
    for mode in SCOPES {
        let model = Recorded::new();
        let designer = FakeClient::new(Vec::<Reply>::new());
        let agent = Arc::new(model.workflow_agent());
        let agent = A2uiAgent::new(agent, A2ui::new(Arc::new(designer)));
        serves_only_alice(AgUiAgent::new(agent), mode, &model).await;
    }
}

#[tokio::test]
async fn test_factory_that_shares_one_agent_session_between_scopes_is_refused() {
    for mode in SCOPES {
        let model = Recorded::new();
        let (agent, session) = (model.agent(), Session::new());
        let source = AgUiWorkflow::per_thread(move |_| Ok(workflow_in(agent.clone(), &session)));
        serves_only_alice(source, mode, &model).await;
    }
}

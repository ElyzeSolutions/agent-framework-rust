//! What does not bind a workflow to a scope, and the ways to serve several people.

use agent_framework_ag_ui::{AgUiWorkflow, RequestFacts};

use crate::support::scopes::*;
use crate::support::workflow::{run_as, texts, yields};
use crate::support::*;

#[tokio::test]
async fn test_snapshot_replay_does_not_bind_the_executors() {
    for mode in SCOPES {
        for is_agent in [false, true] {
            let model = Recorded::new();
            let app = if is_agent {
                app(shown(model.workflow_agent(), true), mode)
            } else {
                app(stored(AgUiWorkflow::new(model.workflow()), true), mode)
            };
            let look = json!({"messages": []});
            let replay = post_with(&app, "alice", "thread-a", &look).await;
            let bob = say_as(&app, "bob", "thread-b", "BOB_FIRST").await;
            let alice = say_as(&app, "alice", "thread-a", "ALICE_LATER").await;
            assert_eq!(types(&replay), ["RUN_STARTED", "RUN_FINISHED"]);
            is_completed(&bob);
            is_conflict(&alice);
            assert_eq!(model.calls(), 1);
        }
    }
}

#[tokio::test]
async fn test_workflow_run_without_a_scope_blocks_a_later_scoped_endpoint() {
    for mode in SCOPES {
        let model = Recorded::new();
        let source = AgUiWorkflow::new(model.workflow());
        let input = user_in("thread-local", "LOCAL_ONLY");
        is_completed(&run_as(&source, &input, RequestFacts::new()).await);
        let app = app(source, mode);
        is_conflict(&say_as(&app, "alice", "thread-a", "ALICE_ONLY").await);
        assert_eq!(model.calls(), 1);
    }
}

#[tokio::test]
async fn test_shared_workflow_keeps_one_state_for_every_thread_of_its_scope() {
    for mode in [Mode::SingleUser, Mode::Authorization] {
        let model = Recorded::new();
        let app = app(AgUiWorkflow::new(model.workflow()), mode);
        is_completed(&say_as(&app, "alice", "thread-a", "FIRST_THREAD").await);
        is_completed(&say_as(&app, "alice", "thread-b", "SECOND_THREAD").await);
        assert!(model.saw("FIRST_THREAD", 1));
        let sessions = model.sessions();
        assert_eq!(sessions[0], sessions[1]);
    }
}

#[tokio::test]
async fn test_workflow_factory_isolates_scopes_and_keeps_each_scope_history() {
    for mode in SCOPES {
        for is_stored in [false, true] {
            for thread in ["thread-a", "thread-b"] {
                let model = Recorded::new();
                let agent = model.agent();
                let source = AgUiWorkflow::per_thread(move |_| Ok(workflow_of(agent.clone())));
                let app = app(stored(source, is_stored), mode);
                is_completed(&say_as(&app, "alice", "thread-a", "ALICE_FIRST").await);
                is_completed(&say_as(&app, "bob", thread, "BOB_FIRST").await);
                is_completed(&say_as(&app, "alice", "thread-a", "ALICE_SECOND").await);
                assert_eq!(model.calls(), 3);
                // Each one goes on from the own state.
                assert!(!model.saw("ALICE_FIRST", 1));
                assert!(model.saw("ALICE_FIRST", 2));
                assert!(!model.saw("BOB_FIRST", 2));
                let sessions = model.sessions();
                assert_ne!(sessions[0], sessions[1]);
                assert_eq!(sessions[0], sessions[2]);
            }
        }
    }
}

#[tokio::test]
async fn test_shared_workflow_without_agent_executor_is_not_bound_to_a_scope() {
    for mode in SCOPES {
        let app = app(yields(vec![workflow::say("Workflow response")]), mode);
        for (person, thread) in [("alice", "thread-a"), ("bob", "thread-b")] {
            let events = say_as(&app, person, thread, "HELLO").await;
            no_error(&events);
            assert!(texts(&events).contains("Workflow response"));
        }
    }
}

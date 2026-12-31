//! `claim_agent_executors`: in Rust the parts of a workflow have marks, and a server claims all of them at once.

use std::sync::{Arc, Barrier};

use agent_framework_ag_ui::{A2ui, A2uiAgent};
use agent_framework_core::{Agent, OwnState as _, OwnerMark, Session};
use agent_framework_testkit::{FakeClient, Reply};
use agent_framework_workflows::{AgentExecutor, SubWorkflow, Workflow, WorkflowBuilder};

use crate::support::scopes::*;

/// `claim_agent_executors(workflow, scope)`
fn claim(workflow: &Workflow, scope: impl Into<Option<&'static str>>) -> bool {
    OwnerMark::claim(&workflow.owners(), scope.into())
}

/// `claim_workflow_agent(agent, scope)`. An agent without an own state is free for all.
fn claim_agent(agent: &dyn Agent, scope: impl Into<Option<&'static str>>) -> bool {
    let state = agent.own_state();
    state.is_none_or(|state| OwnerMark::claim(&state.owners(), scope.into()))
}

fn workflow() -> Workflow {
    Recorded::new().workflow()
}

#[test]
fn test_claim_binds_agent_executors_to_the_first_scope() {
    let workflow = workflow();
    assert!(claim(&workflow, "scope-a"));
    assert!(claim(&workflow, "scope-a"));
    assert!(!claim(&workflow, "scope-b"));
}

#[test]
fn test_claim_binds_unscoped_runs_to_their_own_owner() {
    let workflow = workflow();
    assert!(claim(&workflow, None));
    assert!(claim(&workflow, None));
    assert!(!claim(&workflow, "scope-a"));
}

#[test]
fn test_claim_refuses_an_unscoped_run_on_scoped_executors() {
    let workflow = workflow();
    assert!(claim(&workflow, "scope-a"));
    assert!(!claim(&workflow, None));
}

#[test]
fn test_claim_binds_the_session_of_every_agent_executor() {
    let (agent, session) = (Recorded::new().agent(), Session::new());
    let first = workflow_in(agent.clone(), &session);
    let second = workflow_in(agent, &session);
    assert!(claim(&first, "scope-a"));
    assert!(!claim(&second, "scope-b"));
    assert!(claim(&second, "scope-a"));
}

#[test]
fn test_claim_allows_executors_of_one_workflow_to_share_a_session() {
    let (agent, session) = (Arc::new(Recorded::new().agent()), Session::new());
    let executor = |id: &str| {
        let agent = Arc::<agent_framework_agent::ChatAgent>::clone(&agent);
        let executor = AgentExecutor::new(agent).id(id).session(&session);
        executor.build().unwrap()
    };
    let (writer, reviewer) = (executor("writer"), executor("reviewer"));
    let builder = WorkflowBuilder::new(&writer).output_from([&reviewer]);
    let workflow = builder.edge(&writer, &reviewer).build().unwrap();
    assert!(claim(&workflow, "scope-a"));
    assert!(claim(&workflow, "scope-a"));
    assert!(!claim(&workflow, "scope-b"));
}

/// Two sessions with the same id are still two sessions.
#[test]
fn test_claim_keeps_distinct_sessions_that_compare_equal_apart() {
    let agent = Recorded::new().agent();
    let first = workflow_in(agent.clone(), &Session::with_id("same"));
    let second = workflow_in(agent, &Session::with_id("same"));
    assert!(claim(&first, "scope-a"));
    assert!(claim(&second, "scope-b"));
    assert!(!claim(&first, "scope-b"));
    assert!(!claim(&second, "scope-a"));
}

#[test]
fn test_claim_covers_agent_executors_inside_nested_workflows() {
    let inner = workflow();
    let outer = alone_in(&SubWorkflow::new("inner", &inner).build().unwrap());
    assert!(claim(&outer, "scope-a"));
    assert!(!claim(&inner, "scope-b"));
    assert!(!claim(&outer, "scope-b"));
}

#[test]
fn test_claim_covers_workflows_behind_a_wrapped_workflow_agent() {
    let inner = workflow();
    let outer = workflow_of(as_agent(&inner));
    assert!(claim(&outer, "scope-a"));
    assert!(!claim(&inner, "scope-b"));
}

#[test]
fn test_claim_workflow_agent_ignores_agents_that_run_no_workflow() {
    let agent = Recorded::new().agent();
    assert!(claim_agent(&agent, "scope-a"));
    assert!(claim_agent(&agent, "scope-b"));
    assert!(claim_agent(&agent, None));
}

#[test]
fn test_claim_workflow_agent_looks_through_a2ui_runners() {
    let workflow = workflow();
    let around = |agent: Arc<dyn Agent>| {
        let designer = FakeClient::new(Vec::<Reply>::new());
        A2uiAgent::new(agent, A2ui::new(Arc::new(designer)))
    };
    let wrapped = around(Arc::new(around(Arc::new(as_agent(&workflow)))));
    assert!(claim_agent(&wrapped, "scope-a"));
    assert!(!claim(&workflow, "scope-b"));
    assert!(!claim_agent(&wrapped, "scope-b"));
}

#[test]
fn test_claim_is_atomic_across_threads() {
    const THREADS: usize = 16;
    let workflow = workflow();
    let start = Barrier::new(THREADS);
    let winners = std::thread::scope(|scope| {
        let one = |index: usize| {
            let (workflow, start) = (&workflow, &start);
            scope.spawn(move || {
                start.wait();
                OwnerMark::claim(&workflow.owners(), Some(&format!("scope-{index}")))
            })
        };
        let threads: Vec<_> = (0..THREADS).map(one).collect();
        let results = threads.into_iter().map(|thread| thread.join().unwrap());
        results.filter(|is_owner| *is_owner).count()
    });
    assert_eq!(winners, 1);
}

#[test]
fn test_claim_does_not_keep_executors_alive() {
    let agent = Arc::new(Recorded::new().agent());
    let shared = Arc::<agent_framework_agent::ChatAgent>::clone(&agent);
    let workflow = only(&AgentExecutor::new(shared).build().unwrap());
    assert!(claim(&workflow, "scope-a"));
    drop(workflow);
    assert_eq!(Arc::strong_count(&agent), 1);
}

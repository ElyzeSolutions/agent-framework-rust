//! To whom the conversations in a workflow belong.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Agent, OwnState as _, OwnerMark, RunRequest, Session};
use agent_framework_testkit::{FakeClient, Reply, in_time};
use agent_framework_workflows::{
    AgentExecutor, Any, Context, Executor, FunctionWorkflow, RunContext, RunState, SubWorkflow,
    Workflow, WorkflowBuilder,
};

fn agent(name: &str) -> Arc<dyn Agent> {
    let client = FakeClient::new(Vec::<Reply>::new());
    Arc::new(ChatAgent::builder(client).name(name).build().unwrap())
}

fn only(start: &Executor) -> Workflow {
    WorkflowBuilder::new(start).build().unwrap()
}

fn claim(workflow: &Workflow, owner: &str) -> bool {
    OwnerMark::claim(&workflow.owners(), Some(owner))
}

#[test]
fn a_workflow_with_an_agent_belongs_to_the_first_one() {
    let workflow = only(&AgentExecutor::new(agent("writer")).build().unwrap());
    assert!(claim(&workflow, "anna"));
    assert!(claim(&workflow.clone(), "anna"));
    assert!(!claim(&workflow, "ben"));
}

#[test]
fn a_workflow_without_an_agent_belongs_to_nobody() {
    let start = Executor::function(
        "start",
        |text: String, ctx: Context<(), String>| async move {
            ctx.output(text);
            Ok(())
        },
    );
    let workflow = only(&start.unwrap());
    assert!(claim(&workflow, "anna"));
    assert!(claim(&workflow, "ben"));
}

/// A handler that starts agents, or that keeps a conversation in another way. Nobody can see into it.
#[test]
fn an_executor_that_remembers_its_caller_belongs_to_the_first_one() {
    let quiet = || Executor::builder("start").on(|_: String, _: Context| async { Ok(()) });
    let all = [
        quiet().holds_agents([agent("writer")]),
        quiet().on_forget(|| ()),
        quiet().remembers_caller(),
    ];
    for start in all {
        let workflow = only(&start.build().unwrap());
        assert!(claim(&workflow, "anna"));
        assert!(!claim(&workflow, "ben"));
    }
}

/// It keeps the open question and the results of its steps.
#[test]
fn a_function_belongs_to_the_first_one() {
    let function = async |text: String, _: RunContext| Ok(text);
    let build = || FunctionWorkflow::builder("echo", function).build();
    let (one, two) = (build(), build());
    let claim =
        |workflow: &FunctionWorkflow, owner| OwnerMark::claim(&workflow.owners(), Some(owner));
    assert!(claim(&one, "anna"));
    assert!(claim(&one.clone(), "anna"));
    assert!(!claim(&one, "ben"));
    assert!(claim(&two, "ben"));
}

/// Two workflows are two instances, but the conversation is one.
#[test]
fn a_shared_session_has_one_owner() {
    let session = Session::new();
    let build = || {
        let executor = AgentExecutor::new(agent("writer")).session(&session);
        only(&executor.build().unwrap())
    };
    let (one, two) = (build(), build());
    assert!(claim(&one, "anna"));
    assert!(!claim(&two, "ben"));
    assert!(claim(&two, "anna"));
}

#[test]
fn the_parts_inside_of_others_count_too() {
    let inner = only(&AgentExecutor::new(agent("writer")).build().unwrap());
    let nested = only(&SubWorkflow::new("nested", &inner).build().unwrap());
    let as_agent = inner.as_agent().name("inside").build().unwrap();
    let hidden = only(
        &AgentExecutor::new(Arc::new(as_agent.clone()))
            .build()
            .unwrap(),
    );
    assert!(claim(&nested, "anna"));
    assert!(!claim(&inner, "ben"));
    assert!(!claim(&hidden, "ben"));
    let marks = as_agent.own_state().unwrap().owners();
    assert!(!OwnerMark::claim(&marks, Some("ben")));

    let names = |workflow: &Workflow| -> Vec<String> {
        let agents = workflow.agents().into_iter();
        agents
            .filter_map(|agent| Some(agent.info().name.as_ref()?.to_string()))
            .collect()
    };
    assert_eq!(names(&nested), ["writer"]);
    assert_eq!(names(&hidden), ["inside"]);
}

/// An agent of the usual kind keeps all in the session of its caller.
#[test]
fn a_chat_agent_has_no_own_state() {
    assert!(agent("writer").own_state().is_none());
}

/// A workflow that asks two questions. After the cancel of the first one, it asks again for so many times.
fn stubborn(times: u32) -> (Workflow, Arc<AtomicU32>) {
    let cancelled = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&cancelled);
    let start = Executor::builder("start")
        .on(|_: String, ctx: Context<Any, Any>| async move {
            ctx.ask_with_id::<_, String>("first", "Really?".to_owned());
            ctx.ask_with_id::<_, String>("second", "Sure?".to_owned());
            Ok(())
        })
        .on_answer(|_: String, _: String, _: Context<Any, Any>| async { Ok(()) })
        .on_cancel(move |_, ctx: Context<Any, Any>| {
            if count.fetch_add(1, Ordering::SeqCst) < times {
                ctx.ask_with_id::<_, String>("first", "Really?".to_owned());
            }
            async { Ok(()) }
        });
    (only(&start.build().unwrap()), cancelled)
}

fn open(workflow: &Workflow) -> Vec<String> {
    let mut ids: Vec<String> = workflow
        .open_requests()
        .into_iter()
        .map(|request| request.request_id)
        .collect();
    ids.sort_unstable();
    ids
}

/// Nobody sees a question that comes up while another one is cancelled. So it must not stay open, but a workflow that asks for ever
/// must not hold the host for ever.
#[tokio::test]
async fn a_cancel_takes_back_what_nobody_will_see() {
    for (times, calls, left) in [
        (0, 1, vec!["second"]),
        (1, 2, vec!["second"]),
        (9, 3, vec!["first", "second"]),
    ] {
        let (workflow, cancelled) = stubborn(times);
        in_time(workflow.run("go".to_owned())).await.unwrap();
        assert_eq!(open(&workflow), ["first", "second"]);
        let cancel = |id: &str| workflow.cancel([id.to_owned()].into(), RunRequest::default());
        in_time(cancel("nobody asked this")).await.unwrap();
        assert_eq!(cancelled.load(Ordering::SeqCst), 0);
        in_time(cancel("first")).await.unwrap();
        assert_eq!(cancelled.load(Ordering::SeqCst), calls);
        assert_eq!(open(&workflow), left);
        assert_eq!(workflow.status(), RunState::IdleWithPendingRequests);
    }
}

/// The host stopped the request. The cancel stops too, and it says so.
#[tokio::test]
async fn a_stopped_cancel_is_an_error() {
    let (workflow, _) = stubborn(0);
    in_time(workflow.run("go".to_owned())).await.unwrap();
    let run = RunRequest::default();
    run.stop.stop("the person left");
    let error = in_time(workflow.cancel(["first".to_owned()].into(), run));
    assert_eq!(error.await.unwrap_err().kind(), ErrorKind::Cancelled);
}

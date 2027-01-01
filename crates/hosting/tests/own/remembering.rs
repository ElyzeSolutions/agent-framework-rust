//! An agent that remembers something itself does not serve two people, wherever it is.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{AgentClient, AgentTool, ChatAgent, SessionRoutes};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Agent, StopToken};
use agent_framework_hosting::{AgentState, WorkflowState};
use agent_framework_testkit::{ActingAgent, FakeClient, in_time};
use agent_framework_workflows::{WorkflowAgent, WorkflowBuilder};

use crate::workflows::{key, messages};

/// A workflow as an agent. Its executor keeps the conversation of the agent inside.
fn remembering() -> WorkflowAgent {
    let agent: Arc<dyn Agent> = Arc::new(ActingAgent::saying("ok"));
    let workflow = WorkflowBuilder::new(&agent).name("inner").build().unwrap();
    workflow.as_agent().build().unwrap()
}

/// An agent that has the workflow behind a tool.
fn with_tool(workflow: &WorkflowAgent) -> ChatAgent {
    let tool = AgentTool::new(workflow.clone()).name("ask").build();
    let builder = ChatAgent::builder(FakeClient::default()).tools(tool.unwrap());
    builder.name("outer").build().unwrap()
}

#[tokio::test]
async fn one_agent_for_all_requests_has_no_workflow_behind_a_tool() {
    let state = AgentState::new(with_tool(&remembering()));
    let error = state.agent().await.err().unwrap();
    assert!(
        error.to_string().contains("behind one of its tools"),
        "{error}"
    );
}

/// A session chooses one of two clients, and the second one is an agent with its own memory.
#[tokio::test]
async fn one_agent_for_all_requests_has_no_workflow_behind_a_route() {
    let client = SessionRoutes::builder()
        .route("plain", FakeClient::default())
        .route("flow", AgentClient::new(remembering()))
        .build()
        .unwrap();
    let agent = ChatAgent::builder(client).name("outer").build().unwrap();
    let error = AgentState::new(agent).agent().await.err().unwrap();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
}

#[tokio::test]
async fn a_factory_for_each_request_gives_no_memory_a_second_time() {
    let shared = remembering();
    let copies = {
        let shared = shared.clone();
        AgentState::from_factory_each_time("flow", move || {
            let copy = shared.clone();
            async move { Ok(copy) }
        })
    };
    let tools = AgentState::from_factory_each_time("flow", move || {
        let agent = with_tool(&shared);
        async move { Ok(agent) }
    });
    copies.agent().await.unwrap();
    // The same memory in another state is not free either.
    for state in [&copies, &copies, &tools] {
        let error = state.agent().await.err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains("an earlier request"), "{error}");
    }

    let good = AgentState::from_factory_each_time("flow", async || Ok(with_tool(&remembering())));
    for _ in 0..3 {
        good.agent().await.unwrap();
    }
    // An agent that remembers nothing can be the same one.
    let same = ActingAgent::saying("ok");
    let same = AgentState::from_factory_each_time("same", move || {
        let same = same.clone();
        async move { Ok(same) }
    });
    for _ in 0..2 {
        same.agent().await.unwrap();
    }
}

#[tokio::test]
async fn a_new_executor_around_the_same_workflow_agent_is_refused() {
    let inputs = Arc::new(Mutex::new(0));
    let runs = Arc::clone(&inputs);
    let shared: Arc<dyn Agent> = Arc::new(remembering());
    let state = WorkflowState::new("outer", move || {
        *runs.lock().unwrap() += 1;
        let workflow = WorkflowBuilder::new(&shared).name("outer").build();
        async move { workflow }
    });
    let opened = state.open(&key(&state, "chat"), &StopToken::new()).await;
    let error = opened.err().unwrap();
    assert!(
        error.to_string().contains("remembers something itself"),
        "{error}"
    );
    assert_eq!(*inputs.lock().unwrap(), 2);

    // Built again for each turn, it is allowed.
    let state = WorkflowState::new("outer", async || {
        let inner: Arc<dyn Agent> = Arc::new(remembering());
        WorkflowBuilder::new(&inner).name("outer").build()
    });
    let turn = state.open(&key(&state, "chat"), &StopToken::new()).await;
    let turn = turn.unwrap();
    let run = turn.run(|workflow| workflow.run(messages("hello")));
    in_time(run).await.unwrap();
}

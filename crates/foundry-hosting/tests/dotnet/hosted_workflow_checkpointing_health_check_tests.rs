//! `HostedWorkflowCheckpointingHealthCheckTests.cs`: a workflow must not run where the host cannot keep its state.
//!
//! .NET says it with its readiness. Here the server does not start, or the request fails before the run.

use std::sync::Arc;

use agent_framework_agent::{ChatAgent, ProvidedAgent};
use agent_framework_core::Agent;
use agent_framework_core::types::{Message, Result};
use agent_framework_foundry_hosting::{AgentSource, FoundryServer, HostConfig};
use agent_framework_testkit::{FakeClient, in_time, say};
use agent_framework_workflows::{
    Context, Executor, InMemoryCheckpointStorage, WorkflowAgent, WorkflowBuilder,
};

fn workflow_agent(storage: Option<InMemoryCheckpointStorage>) -> WorkflowAgent {
    let echo = |messages: Vec<Message>, context: Context<(), String>| async move {
        context.output(messages.iter().map(Message::text).collect());
        Ok(())
    };
    let mut workflow = WorkflowBuilder::new(Executor::function("echo", echo).unwrap());
    if let Some(storage) = storage {
        workflow = workflow.checkpoints(Arc::new(storage));
    }
    workflow.build().unwrap().as_agent().build().unwrap()
}

fn wrapped(agent: Arc<dyn Agent>) -> ProvidedAgent {
    ProvidedAgent::new(agent, Vec::new()).unwrap()
}

/// All ways in which a program can give this agent to a host.
async fn assert_refused(agent: ProvidedAgent) {
    let errors = [
        AgentSource::<()>::new(agent.clone()).err(),
        AgentSource::<()>::new(Arc::new(agent.clone())).err(),
        made(agent).await.err(),
    ];
    for error in errors {
        let error = error.expect("a workflow behind a wrapper must be refused");
        assert!(error.message().contains("do not support WorkflowAgent"));
    }
}

fn serve(source: &AgentSource<()>) -> Result<FoundryServer> {
    FoundryServer::from(HostConfig::default()).serve_agent("Protocol", source)
}

async fn made(agent: ProvidedAgent) -> Result<Arc<dyn Agent>> {
    let source = AgentSource::from_factory(move |_: Arc<()>| {
        let agent = agent.clone();
        async move { Ok(agent) }
    });
    in_time(source.agent(&Arc::new(()))).await
}

#[tokio::test]
async fn check_health_async_workflow_agent_behind_a_wrapper_is_still_reported_async() {
    let agent = workflow_agent(Some(InMemoryCheckpointStorage::new()));
    assert_refused(wrapped(Arc::new(wrapped(Arc::new(agent))))).await;
}

#[tokio::test]
async fn check_health_async_wrapped_workflow_without_own_manager_is_unhealthy_async() {
    assert_refused(wrapped(Arc::new(workflow_agent(None)))).await;
}

#[tokio::test]
async fn check_health_async_agent_that_does_not_run_a_workflow_is_passed_over_async() {
    let agent = ChatAgent::builder(FakeClient::new([say("ok")]))
        .build()
        .unwrap();
    let agent = wrapped(Arc::new(agent));
    assert!(AgentSource::<()>::new(agent.clone()).is_ok());
    let source = AgentSource::new(Arc::new(agent.clone())).unwrap();
    assert!(serve(&source).is_ok());
    assert!(made(agent).await.is_ok());
}

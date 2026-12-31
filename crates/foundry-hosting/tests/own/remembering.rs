//! An agent that remembers something itself does not serve two requests, wherever it is.

use std::sync::Arc;

use agent_framework_agent::{AgentTool, ChatAgent};
use agent_framework_core::Agent;
use agent_framework_foundry_hosting::{AgentSource, FoundryServer, HostConfig, WorkflowSource};
use agent_framework_testkit::{ActingAgent, FakeClient};
use agent_framework_workflows::WorkflowBuilder;

#[tokio::test]
async fn a_host_refuses_a_workflow_behind_a_tool_and_behind_a_shared_agent() {
    let remembers = ActingAgent::saying("ok").remembering();
    let tool = AgentTool::new(remembers.clone()).name("ask").build();
    let holds = ChatAgent::builder(FakeClient::default()).tools(tool.unwrap());
    let holds = holds.build().unwrap();
    let made = {
        let holds = holds.clone();
        AgentSource::<()>::from_factory(move |_| {
            let holds = holds.clone();
            async move { Ok(holds) }
        })
    };
    let serve = |agent: Arc<dyn Agent>| {
        let source = AgentSource::<()>::from_shared(agent);
        let server = FoundryServer::from(HostConfig::default());
        server.serve_agent("Protocol", &source).unwrap_err()
    };
    let errors = [
        AgentSource::<()>::new(holds.clone()).unwrap_err(),
        serve(Arc::new(holds)),
        serve(Arc::new(remembers)),
        made.agent(&Arc::new(())).await.err().unwrap(),
    ];
    for error in errors {
        let text = error.message();
        assert!(text.contains("do not support WorkflowAgent"), "{text}");
    }
}

#[tokio::test]
async fn two_new_workflows_do_not_have_one_agent_that_remembers() {
    let source = |agent: ActingAgent| {
        let agent: Arc<dyn Agent> = Arc::new(agent);
        WorkflowSource::<()>::new(move |_| {
            let workflow = WorkflowBuilder::new(&agent).build();
            async move { workflow }
        })
    };
    let request = Arc::new(());
    let harmless = source(ActingAgent::saying("ok"));
    harmless.resolve(&request).await.unwrap();
    harmless.resolve(&request).await.unwrap();

    let shared = source(ActingAgent::saying("ok").remembering());
    shared.resolve(&request).await.unwrap();
    let error = shared.resolve(&request).await.unwrap_err();
    assert!(error.message().contains("cannot share"), "{error}");
}

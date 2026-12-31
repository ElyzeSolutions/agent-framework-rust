//! A workflow needs another host.

use std::sync::Arc;

use agent_framework_core::types::Message;
use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsHost};
use agent_framework_workflows::{Context, Executor, WorkflowAgent, WorkflowBuilder};

use crate::support::Caller;
use crate::support::sessions::Sessions;

fn workflow_agent() -> WorkflowAgent {
    let echo = |messages: Vec<Message>, context: Context<(), String>| async move {
        let text = messages.last().map(Message::text);
        context.output(text.unwrap_or_default());
        Ok(())
    };
    let echo = Executor::function("echo", echo).unwrap();
    let workflow = WorkflowBuilder::new(&echo).build().unwrap();
    workflow.as_agent().build().unwrap()
}

#[test]
fn test_rejects_instance_before_sdk_construction() {
    let error = AgentSource::<InvocationRequest>::new(workflow_agent()).unwrap_err();
    assert!(error.message().contains("do not support WorkflowAgent"));
}

#[tokio::test]
async fn test_rejects_factory_result_before_dispatch() {
    for is_stream in [false, true] {
        let source =
            AgentSource::from_factory(|_: Arc<InvocationRequest>| async { Ok(workflow_agent()) });
        let sessions = Sessions::default();
        let host = InvocationsHost::new(source).sessions(Arc::new(sessions.clone()));
        let reply = Caller::local(host).say("hello", is_stream).await;
        reply.assert_unprepared();
        assert!(!is_stream || reply.events().len() == 1);
        assert_eq!(sessions.contexts().len(), 0);
    }
}

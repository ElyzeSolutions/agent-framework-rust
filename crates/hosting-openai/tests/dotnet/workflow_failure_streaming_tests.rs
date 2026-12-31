//! `WorkflowFailureStreamingTests.cs`

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::Logs;
use agent_framework_workflows::{Context, Executor, WorkflowAgent, WorkflowBuilder};
use serde_json::json;

use crate::site::Site;

const SECRET: &str = "The step could not reach its backing store.";

/// A server whose workflow fails at each turn.
fn site() -> Site {
    let state = AgentState::from_factory_each_time(
        "failing-workflow",
        async || -> Result<WorkflowAgent> {
            let fail = |_: Vec<Message>, _: Context<(), Message>| async move {
                Err(Error::new(ErrorKind::Agent, SECRET).into())
            };
            let step = Executor::function("failing-step", fail)?;
            let flow = WorkflowBuilder::new(&step)
                .name("failing-workflow")
                .build()?;
            flow.as_agent().build()
        },
    );
    let server = ResponsesServer::new(state);
    Site::new(|rule, limits| server.router(rule, limits))
}

/// .NET has a setting that shows the reason to the caller. Here it is in no answer, and in the log only when private data is allowed.
#[tokio::test]
async fn hosted_workflow_failure_non_streaming_returns_server_error_with_host_selected_text_async()
{
    let logs = Logs::start();
    let answer = site().post("/responses", &json!({"input": "hello"})).await;
    assert!(!answer.text.contains(SECRET) && !answer.text.contains("failing-step"));
    let error = answer.error(500);
    assert_ne!(error, "");
    let lines = logs.texts().join("\n");
    assert!(!lines.contains(SECRET), "{lines}");
}

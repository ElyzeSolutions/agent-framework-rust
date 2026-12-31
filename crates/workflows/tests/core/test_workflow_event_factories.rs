use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_workflows::{Context, Executor, WorkflowBuilder};

use crate::helpers::named;

#[tokio::test]
async fn test_workflow_event_emit_still_returns_data_event() {
    let show = Executor::function("t", |text: String, ctx: Context| async move {
        ctx.emit("data", AgentResponse::from(Message::assistant(text)));
        Ok(())
    });
    let workflow = WorkflowBuilder::new(show.unwrap()).build().unwrap();
    let result = workflow.run("x".to_owned()).await.unwrap();
    let events = named(result.events(), "data");
    assert_eq!(events.len(), 1);
    let response: AgentResponse = events[0].data().unwrap().get().unwrap();
    assert_eq!(response.text(), "x");
}

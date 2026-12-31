//! The address itself: its answer, its options, and checkpoints over the wire.

use agent_framework_workflows::InMemoryCheckpointStorage;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_ag_ui::{AgUiAgent, AgUiWorkflow, EndpointBuilder};
use agent_framework_testkit::FakeClient;
use agent_framework_workflows::{Context, Executor, WorkflowBuilder};

use crate::support::workflow::{checkpoints, say, starts, storage, yields};
use crate::support::*;

#[tokio::test]
async fn test_add_endpoint_with_workflow_protocol() {
    let endpoint = endpoint(yields(vec![say("Workflow response")]));
    let answer = send(&endpoint, &user("Hello")).await;
    assert_eq!(
        answer.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
    let events = answer.events();
    has_type(&events, "RUN_STARTED");
    has_type(&events, "TEXT_MESSAGE_CONTENT");
    has_type(&events, "RUN_FINISHED");
}

#[tokio::test]
async fn test_add_endpoint_workflow_checkpointing_over_the_wire() {
    let start = starts("start", |ctx| async move {
        ctx.send_to("finish", "hello".to_owned());
        Ok(())
    });
    let start = start.build().unwrap();
    let finish = |message: String, ctx: Context<(), String>| async move {
        ctx.output(format!("{message}-done"));
        Ok(())
    };
    let finish = Executor::function("finish", finish).unwrap();
    let workflow = WorkflowBuilder::new(&start).edge(&start, &finish);
    let workflow = workflow.build().unwrap();
    let storage = storage();
    let source = AgUiWorkflow::new(workflow.clone())
        .checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage));
    let talk = Talk::new(source, "thread-cp");
    no_error(&talk.say("go").await);

    let ids = checkpoints(&storage, &workflow).await;
    let first = ids.first().expect("a checkpoint");
    let input = json!({"messages": [], "forwardedProps": {"checkpoint_id": first}});
    let events = talk.send(&input).await;
    has_type(&events, "RUN_FINISHED");
    no_error(&events);
    // The run does the round again that was open. Without the checkpoint it has no text.
    has_type(&events, "TEXT_MESSAGE_CONTENT");
}

#[tokio::test]
async fn test_add_endpoint_accepts_transport_options_for_supported_runners() {
    async fn check(builder: EndpointBuilder) {
        let answer = send(&builder.build().unwrap(), &user("Hello")).await;
        assert_eq!(
            answer.header("content-type"),
            "text/event-stream; charset=utf-8"
        );
        bookends(&answer.events());
    }
    let agent = || AgUiAgent::new(chat_agent(&FakeClient::new([says("Hi")]), NO_TOOLS));
    let workflow = || yields(vec![say("Workflow response")]);
    let half = Some(Duration::from_millis(500));
    check(open_to(agent(), SCOPE).keepalive(half).detached()).await;
    check(open_to(agent(), SCOPE).keepalive(None)).await;
    check(open_to(workflow(), SCOPE).keepalive(half).detached()).await;
    check(open_to(workflow(), SCOPE).keepalive(None)).await;
}

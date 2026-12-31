//! `HandoffAgentExecutorTests.cs`

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate};
use agent_framework_core::{MiddlewareSet, StopToken, Tool, ToolCall, from_fn};
use agent_framework_orchestrations::{HandoffAgentUserRequest, HandoffBuilder};
use agent_framework_testkit::{FakeClient, in_time, say, tool};
use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage, WorkflowEvent};
use tokio::sync::Notify;

use crate::common::{done, streamed};
use crate::handoff::{agent, asks, built, gives, pair, question, run, team};

/// How many updates and how many whole answers the reader of a run gets.
async fn outputs(is_streamed: bool) -> (usize, usize) {
    let client = FakeClient::new([say("Hello World!")]);
    let start = team([("agent", &client)])
        .build()
        .unwrap()
        .run("go".to_owned());
    let events = if is_streamed {
        streamed(start).await
    } else {
        done(start).await.events().to_vec()
    };
    let (mut updates, mut answers) = (0, 0);
    for event in &events {
        if let WorkflowEvent::Output { data, .. } = event {
            updates += usize::from(data.is::<AgentResponseUpdate>());
            answers += usize::from(data.is::<AgentResponse>());
        }
    }
    (updates, answers)
}

#[tokio::test]
async fn test_handoff_agent_executor_emits_streaming_updates_iff_configured_async() {
    assert!(outputs(true).await.0 > 0);
    assert_eq!(outputs(false).await.0, 0);
}

#[tokio::test]
async fn test_handoff_agent_executor_emits_response_iff_configured_async() {
    assert_eq!(outputs(true).await.1, 0);
    assert_eq!(outputs(false).await.1, 1);
}

#[tokio::test]
async fn test_handoff_agent_executor_preserves_existing_instructions_and_tools_async() {
    let client = FakeClient::new([say("Ok")]);
    let own = tool("BaseTool", &[], |_| String::new());
    let base = built(&client, "agent").instructions("BaseInstructions");
    let base = base.tools([own]).build().unwrap();
    let builder = HandoffBuilder::new([&base, &agent(&FakeClient::default(), "target")]);
    let builder = builder.start_agent(&base);
    run(&builder.handoff_instructions("HandoffInstructions"), "go").await;
    let options = &client.requests()[0].options;
    let both = "BaseInstructions\nHandoffInstructions";
    assert_eq!(options.instructions, Some(both.into()));
    let names: Vec<_> = options.tools.iter().map(Tool::name).collect();
    assert_eq!(names, ["BaseTool", "handoff_to_target"]);
}

/// A run is stopped after the tool of the handoff ran. The next one does not remember it, and the same call id is free again.
#[tokio::test]
async fn test_handoff_agent_executor_cancellation_does_not_retain_handoff_candidate_async() {
    let client = FakeClient::new([
        gives("target", "same-call"),
        say("Completed without handoff.").into(),
        gives("target", "same-call"),
    ]);
    let ran = Arc::new(Notify::new());
    let told = Arc::clone(&ran);
    let is_first = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let hangs = from_fn(move |call: &mut ToolCall, next| {
        let (told, is_first) = (Arc::clone(&told), Arc::clone(&is_first));
        Box::pin(async move {
            let result = next.run(call).await;
            if is_first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                told.notify_one();
                std::future::pending::<()>().await;
            }
            result
        })
    });
    let first = built(&client, "agent").middleware(MiddlewareSet::new().with_tool(hangs));
    let first = first.build().unwrap();
    let target = FakeClient::new([say("target speaks")]);
    let builder = HandoffBuilder::new([&first, &agent(&target, "target")]);
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let shared: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
    let workflow = builder.start_agent(&first).checkpoints(shared);
    let workflow = workflow.build().unwrap();
    let token = StopToken::new();
    let running = workflow.run("one".to_owned()).stop(&token);
    let stop = async {
        ran.notified().await;
        token.stop("enough");
    };
    let (result, ()) = in_time(async { tokio::join!(running.into_future(), stop) }).await;
    assert!(result.is_err());

    // A stopped run goes on from its checkpoint. The first agent works again on the same message.
    let saved = storage.latest("Handoff").await.unwrap().unwrap();
    let again = workflow.resume().checkpoint(saved.checkpoint_id);
    let events = streamed(again).await;
    assert_eq!(asks(&events), pair("agent", "Completed without handoff."));
    assert_eq!(target.calls(), 0);
    let more = HandoffAgentUserRequest::create_response("now give it away");
    let id = question(&events).request_id;
    let events = streamed(workflow.resume().answer(id, more)).await;
    assert_eq!(asks(&events), pair("target", "target speaks"));
}

//! The executors of the workflow and what the caller gets.

use std::sync::Arc;

use agent_framework_core::AgentExt as _;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, RunCheckpoints,
    WorkflowBuilder,
};

use super::super::{agent, capturing, live, texts, two, update_texts, whole};
use crate::helpers::{done, shared, soon};

#[tokio::test]
async fn test_end_to_end_basic_workflow() {
    let agent = agent(&two(("executor1", "Step1"), ("executor2", "Step2")));
    let answer = whole(&agent, "Hello World").await;
    let expected = ["Step1: Hello World", "Step2: Step1: Hello World"];
    assert_eq!(texts(&answer.messages), expected);
}

#[tokio::test]
async fn test_end_to_end_basic_workflow_streaming() {
    let agent = agent(&two(("stream1", "Streaming1"), ("stream2", "Streaming2")));
    let (updates, _) = live(&agent, "Test input").await;
    let expected = [
        "Streaming1: Test input",
        "Streaming2: Streaming1: Test input",
    ];
    assert_eq!(update_texts(&updates), expected);
}

fn processed() -> Executor {
    let handler = |messages: Vec<Message>, ctx: Context<(), String>| async move {
        ctx.output(format!("processed: {}", messages[0].text()));
        Ok(())
    };
    Executor::function("yielding_executor", handler).unwrap()
}

#[tokio::test]
async fn test_workflow_as_agent_yield_output_surfaces_as_agent_response() {
    let workflow = WorkflowBuilder::new(processed()).build().unwrap();
    let direct = done(workflow.run(vec![Message::user("hello")])).await;
    assert_eq!(direct.outputs::<String>(), ["processed: hello"]);
    let answer = whole(&agent(&workflow), "hello").await;
    assert_eq!(texts(&answer.messages), ["processed: hello"]);
    assert_eq!(answer.messages[0].role, Role::ASSISTANT);
}

#[tokio::test]
async fn test_workflow_as_agent_yield_output_surfaces_in_run_stream() {
    let outputs = vec!["first output".to_owned(), "second output".to_owned()];
    let agent = agent(&super::super::yielding(outputs.clone()));
    let (updates, _) = live(&agent, "hello").await;
    assert_eq!(update_texts(&updates), outputs);
}

#[tokio::test]
async fn test_checkpoint_storage_passed_to_workflow() {
    let workflow = capturing(&agent_framework_workflows::Memory::default(), false);
    let agent = agent(&workflow);
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let checkpoints = RunCheckpoints::default().storage(shared(&storage));
    let run = agent.run("Test message").value(checkpoints);
    soon(run.stream().finish()).await.unwrap();
    let saved = storage.list(workflow.name()).await.unwrap();
    assert!(!saved.is_empty(), "the run saves checkpoints");
}

#[tokio::test]
async fn test_zero_output_stream_populates_response_before_after_run() {
    use agent_framework_core::types::{AgentResponse, Result};
    use agent_framework_core::{BoxFuture, ContextProvider, FinishedTurn};
    use agent_framework_workflows::Memory;

    struct Captured(Memory<Vec<AgentResponse>>);
    impl ContextProvider for Captured {
        fn id(&self) -> &'static str {
            "capture"
        }

        fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
            self.0.with(|all| all.push(turn.answer.clone()));
            Box::pin(async { Ok(()) })
        }
    }

    let handler = |messages: Vec<Message>, _: Context<(), String>| async move {
        assert_eq!(messages[0].text(), "hello");
        Ok(())
    };
    let silent = Executor::function("silent", handler).unwrap();
    let build = WorkflowBuilder::new(&silent).output_from([&silent]);
    let captured = Memory::default();
    let agent = build.build().unwrap().as_agent();
    let agent = agent.provider(Captured(captured.clone())).build().unwrap();
    let answer = whole(&agent, "hello").await;
    let (updates, joined) = live(&agent, "hello").await;
    assert_eq!(updates, []);
    assert_eq!((answer.messages, joined.messages), (vec![], vec![]));
    let captured: Vec<usize> =
        captured.with(|all| all.iter().map(|one| one.messages.len()).collect());
    assert_eq!(captured, [0, 0]);
}

/// A list of contents becomes one message.
#[tokio::test]
async fn test_workflow_as_agent_yield_output_with_content_types() {
    let image = Content::uri("https://example.com/image.png", Some("image/png")).unwrap();
    let contents = vec![
        Content::text("text content"),
        Content::data(b"binary data", "application/octet-stream"),
        image,
    ];
    let answer = whole(&agent(&super::super::yielding(contents.clone())), "test").await;
    let found: Vec<_> = answer
        .messages
        .into_iter()
        .map(|one| one.contents)
        .collect();
    let expected: Vec<_> = contents.into_iter().map(|one| vec![one]).collect();
    assert_eq!(found, expected);
}

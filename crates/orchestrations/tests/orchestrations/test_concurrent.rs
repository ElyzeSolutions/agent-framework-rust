//! `test_concurrent.py`

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Message, Role};
use agent_framework_orchestrations::{ConcurrentBuilder, Participant};
use agent_framework_workflows::{
    AgentExecutorRequest, AgentExecutorResponse, CheckpointStorage, Context, Executor,
    InMemoryCheckpointStorage,
};

use crate::common::{done, outputs, pairs, streamed};
use crate::helpers::{TempFolder, checkpoints, is_idle, lines};

/// An executor that answers like an agent.
fn fake(id: &str, reply: &str) -> Executor {
    let reply = Message::assistant(reply);
    let answer = move |request: AgentExecutorRequest, ctx: Context<AgentExecutorResponse>| {
        let reply = reply.clone();
        async move {
            let mut conversation = request.messages;
            conversation.push(reply.clone());
            ctx.send(AgentExecutorResponse {
                executor_id: ctx.executor_id().to_owned(),
                agent_response: reply.into(),
                full_conversation: conversation,
            });
            Ok(())
        }
    };
    Executor::function(id, answer).unwrap()
}

fn two() -> ConcurrentBuilder {
    ConcurrentBuilder::new([fake("agentA", "One"), fake("agentB", "Two")])
}

fn join(answers: &[AgentExecutorResponse], between: &str) -> String {
    let texts = answers.iter().map(|one| one.agent_response.text());
    let mut texts: Vec<String> = texts.collect();
    texts.sort();
    texts.join(between)
}

fn memory() -> Arc<dyn CheckpointStorage> {
    Arc::new(InMemoryCheckpointStorage::new())
}

#[test]
fn test_concurrent_builder_rejects_empty_participants() {
    let error = ConcurrentBuilder::new([] as [Participant; 0]).build();
    let error = error.unwrap_err();
    assert_eq!(error.message(), "participants cannot be empty");
}

#[test]
fn test_concurrent_builder_rejects_duplicate_executors() {
    let error = ConcurrentBuilder::new([fake("dup", "A"), fake("dup", "B")]).build();
    let error = error.unwrap_err();
    assert!(error.message().contains("id 'dup'"), "{error}");
}

#[test]
fn test_concurrent_builder_uses_stable_default_and_custom_name() {
    assert_eq!(two().build().unwrap().name(), "Concurrent");
    let named = two().name("custom-concurrent").build().unwrap();
    assert_eq!(named.name(), "custom-concurrent");
}

#[tokio::test]
async fn test_concurrent_default_aggregator_emits_assistants_only() {
    let all = [
        fake("agentA", "Alpha"),
        fake("agentB", "Beta"),
        fake("agentC", "Gamma"),
    ];
    let workflow = ConcurrentBuilder::new(all).build().unwrap();
    let result = done(workflow.run("prompt: hello world".to_owned())).await;
    assert_eq!(result.output_values().len(), 1);
    let expected = [
        ("assistant", "Alpha"),
        ("assistant", "Beta"),
        ("assistant", "Gamma"),
    ];
    let answer = &result.outputs::<AgentResponse>()[0];
    assert_eq!(lines(&answer.messages), pairs(&expected));
}

#[tokio::test]
async fn test_concurrent_custom_aggregator_callback_is_used() {
    let builder = two().aggregate(
        "summarize",
        |answers| async move { Ok(join(&answers, " | ")) },
    );
    let workflow = builder.build().unwrap();
    let events = streamed(workflow.run("prompt: custom".to_owned())).await;
    assert!(is_idle(&events));
    assert_eq!(outputs(&events), pairs(&[("summarize", "One | Two")]));
}

/// A function that does not wait for anything.
#[tokio::test]
async fn test_concurrent_custom_aggregator_sync_callback_is_used() {
    let summarize = |answers: Vec<AgentExecutorResponse>| {
        let text = join(&answers, " | ");
        std::future::ready(Ok(text))
    };
    let workflow = two().aggregate("summarize", summarize).build().unwrap();
    let events = streamed(workflow.run("prompt: custom sync".to_owned())).await;
    assert_eq!(outputs(&events), pairs(&[("summarize", "One | Two")]));
}

/// An object with an async method, and a function that gives a future.
#[tokio::test]
async fn test_concurrent_custom_aggregator_awaits_awaitable_result() {
    struct Joiner(&'static str);
    impl Joiner {
        async fn join(&self, answers: Vec<AgentExecutorResponse>) -> String {
            tokio::task::yield_now().await;
            join(&answers, self.0)
        }
    }
    let joiner = Arc::new(Joiner(" | "));
    let object = move |answers| {
        let joiner = Arc::clone(&joiner);
        async move { Ok(joiner.join(answers).await) }
    };
    let future = |answers| async { Ok(Joiner(" | ").join(answers).await) };
    for builder in [
        two().aggregate("object", object),
        two().aggregate("future", future),
    ] {
        let run = builder.build().unwrap().run("prompt".to_owned());
        assert_eq!(done(run).await.outputs::<String>(), ["One | Two"]);
    }
}

/// The program names the executor, because a Rust closure has no name.
#[test]
fn test_concurrent_custom_aggregator_uses_callback_name_for_id() {
    let count = |answers: Vec<AgentExecutorResponse>| async move { Ok(answers.len().to_string()) };
    let workflow = two().aggregate("summarize", count).build().unwrap();
    let aggregator = workflow.graph().executor("summarize").unwrap();
    assert_eq!(aggregator.id(), "summarize");
}

#[tokio::test]
async fn test_concurrent_with_aggregator_executor_instance() {
    let aggregate = |answers: Vec<AgentExecutorResponse>, ctx: Context<(), String>| async move {
        ctx.output(join(&answers, " & "));
        Ok(())
    };
    let aggregator = Executor::function("instance_aggregator", aggregate).unwrap();
    let workflow = two().aggregator(&aggregator).build().unwrap();
    let events = streamed(workflow.run("prompt: instance test".to_owned())).await;
    let expected = pairs(&[("instance_aggregator", "One & Two")]);
    assert_eq!(outputs(&events), expected);
}

#[test]
fn test_concurrent_builder_rejects_multiple_calls_to_with_aggregator() {
    let count = |answers: Vec<AgentExecutorResponse>| async move { Ok(answers.len().to_string()) };
    let builder = two().aggregate("one", count).aggregate("two", count);
    let error = builder.build().unwrap_err();
    let expected = "aggregator() has already been called on this builder.";
    assert_eq!(error.message(), expected);
}

/// The checkpoint after the first round has the messages to all participants.
#[tokio::test]
async fn test_concurrent_checkpoint_resume_round_trip() {
    let storage = memory();
    let build = || two().checkpoints(Arc::clone(&storage)).build().unwrap();
    let events = streamed(build().run("checkpoint concurrent".to_owned())).await;
    assert_eq!(outputs(&events).len(), 1);
    let saved = checkpoints(&*storage, "Concurrent").await;
    let resumed = streamed(build().resume().checkpoint(saved[1].as_str())).await;
    assert_eq!(outputs(&resumed), outputs(&events));
}

#[tokio::test]
async fn test_concurrent_checkpoint_runtime_only() {
    let storage = memory();
    let run = two().build().unwrap().run("runtime checkpoint".to_owned());
    let events = streamed(run.storage(Arc::clone(&storage))).await;
    let saved = checkpoints(&*storage, "Concurrent").await;
    assert!(saved.len() >= 2, "{saved:?}");
    let run = two().build().unwrap().resume();
    let run = run.checkpoint(saved[1].as_str()).storage(storage);
    assert_eq!(outputs(&streamed(run).await), outputs(&events));
}

#[tokio::test]
async fn test_concurrent_checkpoint_runtime_overrides_buildtime() {
    let folders = (TempFolder::new(), TempFolder::new());
    let (of_build, of_run) = (folders.0.storage(), folders.1.storage());
    let workflow = two().checkpoints(Arc::clone(&of_build)).build().unwrap();
    let run = workflow.run("override test".to_owned());
    let events = streamed(run.storage(Arc::clone(&of_run))).await;
    assert_eq!(outputs(&events).len(), 1);
    assert_ne!(checkpoints(&*of_run, "Concurrent").await.len(), 0);
    assert_eq!(checkpoints(&*of_build, "Concurrent").await.len(), 0);
}

/// One builder makes several workflows with the same participants.
#[tokio::test]
async fn test_concurrent_builder_reusable_after_build_with_participants() {
    let builder = two();
    for _ in 0..2 {
        let result = done(builder.build().unwrap().run("hello".to_owned())).await;
        let answer = &result.outputs::<AgentResponse>()[0];
        let texts: Vec<_> = answer.messages.iter().map(Message::text).collect();
        assert_eq!(texts, ["One", "Two"]);
        assert_eq!(answer.messages[0].role, Role::ASSISTANT);
    }
}

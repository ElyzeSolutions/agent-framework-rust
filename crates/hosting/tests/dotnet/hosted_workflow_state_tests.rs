//! `HostedWorkflowStateTests.cs`
//!
//! .NET gives one workflow or a function. Here it is always a function, so no person gets the state of another one.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::StopToken;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Error, ErrorKind};
use agent_framework_hosting::{Owner, WorkflowState};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    CheckpointStorage, Context, DataType, Executor, InMemoryCheckpointStorage, Workflow,
    WorkflowBuilder, WorkflowData, WorkflowEvent,
};
use futures_util::StreamExt as _;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::workflows::{
    approval_gate, counting, echo, fan_out, gated, key, messages, say, text_echo, texts,
};

type Build = fn() -> agent_framework_core::types::Result<Workflow>;

/// A host with one storage that the test can read.
fn hosted(build: Build) -> (WorkflowState, Arc<InMemoryCheckpointStorage>) {
    let storage = Arc::new(InMemoryCheckpointStorage::default());
    let shared = Arc::clone(&storage);
    let state = WorkflowState::new("flow", move || async move { build() });
    let state = state.checkpoints(move |_| Arc::<InMemoryCheckpointStorage>::clone(&shared));
    (state, storage)
}

async fn head(storage: &InMemoryCheckpointStorage, name: &str) -> Option<String> {
    let head = storage.latest(name).await.unwrap();
    head.map(|head| head.checkpoint_id)
}

#[tokio::test]
async fn try_get_checkpoint_unknown_session_returns_false() {
    let (state, storage) = hosted(echo);
    let key = key(&state, "unknown");
    let turn = state.open(&key, &StopToken::new()).await.unwrap();
    assert!(turn.earlier().is_none());
    assert!(turn.workflow().last_checkpoint_id().is_none());
    assert!(head(&storage, "echo").await.is_none());
}

#[tokio::test]
async fn run_or_resume_async_invalid_session_id_throws_async() {
    let (state, _) = hosted(echo);
    let owner = Owner::new("ana").unwrap();
    assert!(state.key(&owner, "").is_err());
}

#[tokio::test]
async fn run_or_resume_async_first_turn_runs_and_records_checkpoint_async() {
    let (state, storage) = hosted(echo);
    let result = say(&state, "s1", messages("hello")).await.unwrap();
    assert!(!result.events().is_empty());
    assert_eq!(texts(&result), ["hello"]);
    assert!(head(&storage, "echo").await.is_some());
}

#[tokio::test]
async fn run_or_resume_async_second_turn_resumes_with_new_input_and_completes_async() {
    let (state, storage) = hosted(echo);
    say(&state, "s1", messages("hello")).await.unwrap();
    let first = head(&storage, "echo").await;

    let second = say(&state, "s1", messages("world")).await.unwrap();

    assert_eq!(texts(&second), ["world"]);
    assert_ne!(head(&storage, "echo").await, first);
}

#[tokio::test]
async fn run_or_resume_async_resume_with_pending_request_does_not_block_async() {
    let (state, storage) = hosted(approval_gate);
    let first = say(&state, "s1", "approve deploy".to_owned())
        .await
        .unwrap();
    assert_eq!(first.requests().len(), 1);
    assert!(head(&storage, "gate").await.is_some());

    let again = "approve deploy again".to_owned();
    let second = say(&state, "s1", again).await.unwrap();
    assert_eq!(second.requests().len(), 1);
}

/// .NET writes a warning and gives a result without events. Here the caller learns that the input does not fit.
#[tokio::test]
async fn run_or_resume_async_resume_makes_no_progress_logs_warning_async() {
    let (state, _) = hosted(text_echo);
    let first = say(&state, "s1", "hello".to_owned()).await.unwrap();
    assert_eq!(texts(&first), ["echo:hello"]);

    let error = say(&state, "s1", 42_i64).await.unwrap_err();
    assert!(error.to_string().contains("cannot handle input"), "{error}");

    let next = say(&state, "s1", "again".to_owned()).await.unwrap();
    assert_eq!(texts(&next), ["echo:again"]);
}

#[tokio::test]
async fn run_or_resume_async_cursor_miss_resumes_from_manager_latest_checkpoint_async() {
    let (first, storage) = hosted(counting);
    let result = say(&first, "s1", "go".to_owned()).await.unwrap();
    assert_eq!(texts(&result), ["count:1"]);

    // Another process with the same storage.
    let second = WorkflowState::new("flow", async || counting());
    let second = second.checkpoints(move |_| Arc::<InMemoryCheckpointStorage>::clone(&storage));
    let result = say(&second, "s1", "go".to_owned()).await.unwrap();
    assert_eq!(texts(&result), ["count:2"]);
}

#[tokio::test]
async fn run_or_resume_async_factory_concurrent_different_sessions_run_in_parallel_async() {
    let entered = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let (inside, open) = (Arc::clone(&entered), Arc::clone(&release));
    let state = WorkflowState::new("flow", move || std::future::ready(gated(&inside, &open)));

    let (first, second, ()) = tokio::join!(
        say(&state, "s1", "go".to_owned()),
        say(&state, "s2", "go".to_owned()),
        in_time(async {
            // Both are in the workflow before one can go on.
            entered.acquire_many(2).await.unwrap().forget();
            release.add_permits(2);
        })
    );

    for result in [first, second] {
        assert_eq!(texts(&result.unwrap()), ["count:1"]);
    }
}

#[tokio::test]
async fn run_or_resume_async_factory_first_turn_then_resume_advances_checkpoint_async() {
    let state = WorkflowState::new("flow", async || counting());
    for count in 1..=2 {
        let result = say(&state, "s1", "go".to_owned()).await.unwrap();
        assert_eq!(texts(&result), [format!("count:{count}")]);
    }
}

#[tokio::test]
async fn run_or_resume_async_cached_factory_retries_after_faulted_build_async() {
    let builds = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&builds);
    let state = WorkflowState::new("flow", move || {
        let build = count.fetch_add(1, Ordering::SeqCst);
        std::future::ready(if build == 0 {
            Err(Error::new(ErrorKind::Agent, "transient build failure"))
        } else {
            counting()
        })
    });

    let error = say(&state, "s1", "go".to_owned()).await.unwrap_err();
    assert_eq!(error.to_string(), "transient build failure");
    for count in 1..=2 {
        let result = say(&state, "s1", "go".to_owned()).await.unwrap();
        assert_eq!(texts(&result), [format!("count:{count}")]);
    }
}

/// The first turn builds one more, for the check that no executor comes again.
#[tokio::test]
async fn run_or_resume_async_uncached_factory_builds_per_run_async() {
    let builds = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&builds);
    let state = WorkflowState::new("flow", move || {
        count.fetch_add(1, Ordering::SeqCst);
        std::future::ready(counting())
    });
    for expected in 2..=4 {
        say(&state, "s1", "go".to_owned()).await.unwrap();
        assert_eq!(builds.load(Ordering::SeqCst), expected);
    }
}

#[tokio::test]
async fn run_or_resume_async_non_chat_workflow_resumes_with_new_input_async() {
    let (state, storage) = hosted(counting);
    let first = say(&state, "s1", "go".to_owned()).await.unwrap();
    assert_eq!(texts(&first), ["count:1"]);
    let before = head(&storage, "counting").await;

    let second = say(&state, "s1", "go".to_owned()).await.unwrap();
    assert_eq!(texts(&second), ["count:2"]);
    assert_ne!(head(&storage, "counting").await, before);
}

#[tokio::test]
async fn run_or_resume_async_third_turn_keeps_advancing_checkpoint_async() {
    let (state, storage) = hosted(echo);
    let mut heads = Vec::new();
    for text in ["a", "b", "c"] {
        let result = say(&state, "s1", messages(text)).await.unwrap();
        assert_eq!(texts(&result), [text]);
        heads.push(head(&storage, "echo").await.unwrap());
    }
    assert!(heads[0] != heads[1] && heads[1] != heads[2]);
}

#[tokio::test]
async fn run_or_resume_streaming_async_streams_events_and_resumes_async() {
    let (state, storage) = hosted(echo);
    let mut before = None;
    for text in ["hello", "world"] {
        let key = key(&state, "s1");
        let turn = state.open(&key, &StopToken::new()).await.unwrap();
        let events = turn.stream(|workflow| workflow.run(messages(text)));
        let events: Vec<_> = in_time(events.collect()).await;
        let outputs = events.iter().filter_map(|event| {
            let event = event.as_ref().unwrap();
            let update = event.output::<AgentResponseUpdate>();
            let answer = event.output::<AgentResponse>().map(|answer| answer.text());
            update.map(|update| update.text()).or(answer)
        });
        assert_eq!(outputs.collect::<String>(), text);

        let now = head(&storage, "echo").await;
        assert!(now.is_some() && now != before);
        before = now;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WriterBrief {
    topic: String,
    style: String,
}

impl WorkflowData for WriterBrief {
    fn data_type() -> DataType {
        DataType::named("writer_brief")
    }
}

#[tokio::test]
async fn run_or_resume_async_adapts_responses_input_to_typed_start_executor_async() {
    let state = WorkflowState::new("flow", async || {
        let write = |brief: WriterBrief, ctx: Context<(), String>| async move {
            ctx.output(format!("[{}] {}", brief.style, brief.topic));
            Ok(())
        };
        let writer = Executor::function("writer", write)?;
        WorkflowBuilder::new(&writer).name("brief").build()
    });
    let text = r#"{"topic":"electric SUV","style":"playful"}"#;
    let brief: WriterBrief = serde_json::from_str(text).unwrap();

    let result = say(&state, "s1", brief).await.unwrap();
    assert_eq!(texts(&result), ["[playful] electric SUV"]);
}

#[tokio::test]
async fn run_or_resume_async_resume_with_rejected_input_does_not_hang_async() {
    let (state, _) = hosted(approval_gate);
    let first = say(&state, "s1", "approve".to_owned()).await.unwrap();
    assert_eq!(first.requests().len(), 1);

    let key = key(&state, "s1");
    let turn = state.open(&key, &StopToken::new()).await.unwrap();
    let end = in_time(turn.run(|workflow| workflow.run(42_i64))).await;

    assert!(end.is_err());
    // The question is still there.
    assert_eq!(turn.workflow().open_requests().len(), 1);
}

#[tokio::test]
async fn run_or_resume_async_resume_superstep_with_request_and_downstream_does_not_truncate_async()
{
    let (state, _) = hosted(fan_out);
    for text in ["one", "two"] {
        let result = say(&state, "s1", text.to_owned()).await.unwrap();
        assert_eq!(result.requests().len(), 1);
        assert_eq!(texts(&result), [format!("downstream:{text}")]);
    }
}

#[tokio::test]
async fn run_or_resume_streaming_async_abandoned_after_checkpoint_advances_cursor_async() {
    let (state, storage) = hosted(echo);
    say(&state, "s1", messages("a")).await.unwrap();
    let before = head(&storage, "echo").await;

    let key = key(&state, "s1");
    let turn = state.open(&key, &StopToken::new()).await.unwrap();
    let mut events = Box::pin(turn.stream(|workflow| workflow.run(messages("b"))));
    let is_round =
        |event: &WorkflowEvent| matches!(event, WorkflowEvent::SuperstepCompleted { .. });
    while let Some(event) = in_time(events.next()).await {
        if is_round(&event.unwrap()) {
            break;
        }
    }
    drop(events);

    let after = head(&storage, "echo").await;
    assert!(after.is_some() && after != before);
}

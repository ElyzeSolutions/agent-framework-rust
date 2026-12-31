//! A provider that works one time for each turn works one time for a loop.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_compaction::CompactionProvider;
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{
    Agent as _, AgentExt as _, BoxFuture, ContextProvider, FinishedTurn, MiddlewareSet, RunRequest,
    Session, Tool, ToolContext, ToolError,
};
use agent_framework_harness::looping::AgentLoop;
use agent_framework_testkit::{FakeClient, in_time, say, update};
use futures_util::StreamExt as _;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use super::{Seen, alone, always, goes};
use crate::talk::{Talk, empty_call};

/// Counts its ends, and remembers one value of the program.
#[derive(Clone)]
pub struct Ends {
    id: &'static str,
    is_once: bool,
    count: Arc<AtomicUsize>,
    flags: Seen<Option<Value>>,
}

impl Ends {
    fn new(id: &'static str, is_once: bool) -> Self {
        Self {
            id,
            is_once,
            count: Arc::default(),
            flags: Seen::default(),
        }
    }

    pub fn once() -> Self {
        Self::new("turn-scoped", true)
    }

    fn each_run() -> Self {
        Self::new("run-scoped", false)
    }

    pub fn count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }
}

impl ContextProvider for Ends {
    fn id(&self) -> &str {
        self.id
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.count.fetch_add(1, Ordering::SeqCst);
        self.flags.add(turn.values.json("custom_flag").cloned());
        Box::pin(std::future::ready(Ok(())))
    }

    fn once_per_turn(&self) -> bool {
        self.is_once
    }
}

/// An agent with this provider and a loop of so many rounds.
pub fn looping_with(provider: &Ends, rounds: u32) -> Talk {
    let agent_loop = AgentLoop::new(always).max_rounds(rounds);
    let middleware = MiddlewareSet::new().with_agent(agent_loop);
    Talk::build(|agent| agent.middleware(middleware).provider(provider.clone()))
}

/// The mark of the loop is a typed value of the program, and a client does not get it as an option.
#[tokio::test]
async fn test_loop_marker_is_not_forwarded_to_provider_transport() {
    for is_streamed in [false, true] {
        let once = Ends::once();
        let talk = looping_with(&once, 1).streamed(is_streamed);
        let extra: JsonMap = serde_json::from_value(json!({"provider_option": "kept"})).unwrap();
        let played = talk.run_with("start", |request| {
            request.session = None;
            request.options.extra = extra.clone();
        });
        let _ = played.await.response();
        let options = &talk.client.requests()[0].options;
        assert_eq!(options.extra, extra);
        assert_eq!(options.additional_properties, JsonMap::new());
        assert_eq!(once.count(), 1);
    }
}

async fn check_once(is_streamed: bool) {
    let (once, each) = (Ends::once(), Ends::each_run());
    let agent_loop = AgentLoop::new(always).max_rounds(3);
    let middleware = MiddlewareSet::new().with_agent(agent_loop);
    let talk = Talk::build(|agent| {
        let agent = agent.middleware(middleware);
        agent.provider(once.clone()).provider(each.clone())
    })
    .streamed(is_streamed);
    goes(&talk, "start").await;
    assert_eq!(talk.client.calls(), 3);
    assert_eq!((once.count(), each.count()), (1, 3));
}

#[tokio::test]
async fn test_turn_scoped_after_run_fires_once_per_loop() {
    check_once(false).await;
}

#[tokio::test]
async fn test_turn_scoped_after_run_fires_once_per_loop_streaming() {
    check_once(true).await;
}

#[tokio::test]
async fn test_turn_scoped_after_run_fires_normally_without_loop() {
    let once = Ends::once();
    let talk = Talk::build(|agent| agent.provider(once.clone()));
    goes(&talk, "start").await;
    assert_eq!(once.count(), 1);
}

async fn check_error(is_streamed: bool) {
    let once = Ends::once();
    let talk = looping_with(&once, 5).streamed(is_streamed);
    let boom = Error::new(ErrorKind::ChatClient, "boom on iteration 2");
    talk.says("first").then(boom);
    let error = alone(&talk, "start").await.end.unwrap_err();
    assert!(error.to_string().contains("boom"), "{error}");
    assert_eq!(once.count(), 0);
}

#[tokio::test]
async fn test_turn_scoped_after_run_skipped_on_loop_exception_non_streaming() {
    check_error(false).await;
}

#[tokio::test]
async fn test_turn_scoped_after_run_skipped_on_loop_exception_streaming() {
    check_error(true).await;
}

#[tokio::test]
async fn test_turn_scoped_after_run_skipped_on_streaming_early_close() {
    let once = Ends::once();
    let talk = looping_with(&once, 5);
    for _ in 0..5 {
        talk.then(vec![
            update(vec![Content::text("a")]),
            update(vec![Content::text("b")]),
        ]);
    }
    let mut stream = talk.agent.run("start").stream();
    in_time(async {
        while talk.client.calls() < 2 {
            stream.next().await.unwrap().unwrap();
        }
        stream.close().await.unwrap();
    })
    .await;
    assert_eq!(once.count(), 0);
}

#[test]
fn test_compaction_provider_defers_to_turn_boundary() {
    assert!(CompactionProvider::new().once_per_turn());
}

/// A provider sees the values of the program. It does not see the options, because they belong to the request to the model.
#[tokio::test]
async fn test_turn_scoped_after_run_sees_run_options() {
    let once = Ends::once();
    let talk = looping_with(&once, 2);
    let played = talk.run_with("start", |request| {
        request.session = None;
        request.values = std::mem::take(&mut request.values).with_json("custom_flag", "yes");
    });
    let _ = played.await.response();
    assert_eq!(once.flags.all(), [Some(json!("yes"))]);
}

/// A tool that runs the agent in the cell.
fn runs(agent: &Arc<OnceCell<ChatAgent>>) -> Tool {
    let agent = Arc::clone(agent);
    let run = move |_: JsonMap, _: ToolContext| {
        let agent = Arc::clone(&agent);
        async move {
            let mut request = RunRequest::new("nested task");
            request.session = Some(Session::new());
            let answer = agent.get().unwrap().respond(request).finish().await;
            answer.map_err(|error| ToolError::message(error.to_string()))?;
            Ok::<_, ToolError>("done".to_owned())
        }
    };
    Tool::with_schema("run_inner", "", json!({"type": "object"}), run)
}

#[tokio::test]
async fn test_nested_agent_run_inside_loop_iteration_is_not_suppressed() {
    let (inside, outside) = (Ends::once(), Ends::once());
    let inner = ChatAgent::builder(FakeClient::default()).provider(inside.clone());
    let inner = Arc::new(OnceCell::new_with(Some(inner.build().unwrap())));
    let agent_loop = AgentLoop::new(always).max_rounds(1);
    let middleware = MiddlewareSet::new().with_agent(agent_loop);
    let talk = Talk::build(|agent| {
        let agent = agent.tools(runs(&inner)).middleware(middleware);
        agent.provider(outside.clone())
    });
    talk.calls([empty_call("c1", "run_inner")]).says("finished");
    goes(&talk, "start").await;
    assert_eq!((inside.count(), outside.count()), (1, 1));
}

#[tokio::test]
async fn test_nested_same_agent_run_with_separate_session_is_not_suppressed() {
    let once = Ends::once();
    let cell = Arc::new(OnceCell::new());
    let agent_loop = AgentLoop::new(always).max_rounds(1);
    let middleware = MiddlewareSet::new().with_agent(agent_loop);
    let talk = Talk::build(|agent| {
        let agent = agent.tools(runs(&cell)).middleware(middleware);
        agent.provider(once.clone())
    });
    assert!(cell.set(talk.agent.clone()).is_ok());
    talk.calls([empty_call("c1", "run_inner")]);
    talk.then(say("nested")).says("finished");
    talk.goes("start").await;
    assert_eq!(talk.client.calls(), 3);
    assert_eq!(once.count(), 2);
}

#[tokio::test]
async fn test_concurrent_same_agent_run_during_stream_pause_is_not_suppressed() {
    let once = Ends::once();
    let talk = looping_with(&once, 1);
    let mut stream = talk.agent.run("start").stream();
    in_time(async {
        stream.next().await.unwrap().unwrap();
        let other = talk.agent.run("concurrent turn").session(&Session::new());
        other.await.unwrap();
        while let Some(update) = stream.next().await {
            update.unwrap();
        }
        stream.finish().await.unwrap();
    })
    .await;
    assert_eq!(once.count(), 2);
}

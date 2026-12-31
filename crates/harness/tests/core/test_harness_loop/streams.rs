//! What the reader of a stream gets.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{
    AgentResponse, ChatResponse, Content, ContentKind, ErrorKind, MergeMode, Role, UsageDetails,
};
use agent_framework_core::{
    AgentContext, AgentExt as _, ChatClient, ChatRequest, ChatStream, ClientInfo, Halt,
    MiddlewareSet, StopToken, from_fn,
};
use agent_framework_harness::looping::{AgentLoop, GO_ON, LoopRound};
use agent_framework_testkit::{AgentPlayed, in_time, update};
use futures_util::StreamExt as _;

use super::{COMPLETE, alone, always, asked, goes, has, is_open, looping};
use crate::talk::Talk;

fn streamed_text(played: &AgentPlayed) -> String {
    let contents = played.updates.iter().flat_map(|update| &update.contents);
    contents.filter_map(Content::as_text).collect()
}

#[tokio::test]
async fn test_streaming_reyields_updates_and_final_is_last_iteration() {
    let agent_loop = AgentLoop::new(|round: &LoopRound| round.number < 2);
    let talk = looping(agent_loop, &["first", "second"]).streamed(true);
    let played = alone(&talk, "go").await;
    let text = streamed_text(&played);
    assert!(text.contains("first") && text.contains("second"), "{text}");
    assert_eq!(played.response().text(), "second");
    assert_eq!(talk.client.calls(), 2);
}

fn tokens(input: i64, output: i64) -> UsageDetails {
    UsageDetails::new()
        .with(UsageDetails::INPUT, input)
        .with(UsageDetails::OUTPUT, output)
}

#[tokio::test]
async fn test_streaming_keeps_earlier_iteration_usage_when_snapshots_replace() {
    let talk = looping(AgentLoop::new(always).max_rounds(2), &[]).streamed(true);
    for (number, text) in [(1, "first"), (2, "second")] {
        let usage = Content::usage(tokens(10 * number, number));
        talk.then(vec![
            update(vec![Content::text(text)]),
            update(vec![usage.with_merge_mode(MergeMode::Replace)]),
        ]);
    }
    let played = alone(&talk, "go").await;
    let contents = played.updates.iter().flat_map(|update| &update.contents);
    let usage = contents.filter_map(|content| match &content.kind {
        ContentKind::Usage(usage) => Some((content.merge_mode, usage.usage_details.clone())),
        _ => None,
    });
    let expected = [tokens(10, 1), tokens(30, 3)].map(|usage| (Some(MergeMode::Replace), usage));
    assert_eq!(usage.collect::<Vec<_>>(), expected);
    let joined = AgentResponse::from_updates(played.updates.clone()).unwrap();
    assert_eq!(joined.usage_details, Some(tokens(30, 3)));
    assert_eq!(played.response().usage_details, Some(tokens(20, 2)));
}

#[tokio::test]
async fn test_streaming_injects_nudge_messages_as_user_updates() {
    let agent_loop = AgentLoop::new(always).max_rounds(2);
    let talk = looping(agent_loop, &["first", "second"]).streamed(true);
    let played = alone(&talk, "go").await;
    let updates = played.updates.iter();
    let nudges: Vec<_> = updates
        .filter(|update| update.role == Some(Role::USER))
        .flat_map(|update| &update.contents)
        .filter_map(Content::as_text)
        .collect();
    assert_eq!(nudges, ["Progress so far:\n- first", GO_ON]);
}

#[tokio::test]
async fn test_streaming_stops_at_max_iterations() {
    let talk = looping(AgentLoop::new(always).max_rounds(2), &[]).streamed(true);
    goes(&talk, "go").await;
    assert_eq!(talk.client.calls(), 2);
}

#[tokio::test]
async fn test_streaming_should_continue_marker_stops_and_injects_progress() {
    let answers = ["progress made", &format!("all {COMPLETE}")];
    let talk = looping(AgentLoop::new(is_open).max_rounds(10), &answers).streamed(true);
    goes(&talk, "go").await;
    assert_eq!(talk.client.calls(), 2);
    assert!(has(&asked(&talk.client, 1), "progress made"));
}

#[tokio::test]
async fn test_streaming_middleware_termination_stops_cleanly() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let ends_second = from_fn(move |context: &mut AgentContext, next| {
        let number = counted.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if number > 0 {
                return Err(Halt::Stop);
            }
            next.run(context).await
        })
    });
    let middleware = MiddlewareSet::new()
        .with_agent(AgentLoop::new(always).max_rounds(5))
        .with_agent(ends_second);
    let talk = Talk::build(|agent| agent.middleware(middleware)).streamed(true);
    talk.says("only");
    let played = alone(&talk, "go").await;
    assert_eq!(talk.client.calls(), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(played.response().text(), "only");
    assert!(streamed_text(&played).contains("only"));
}

/// A model whose streams count their ends.
struct Counted {
    info: ClientInfo,
    ends: Arc<AtomicUsize>,
    is_silent: bool,
}

impl ChatClient for Counted {
    fn info(&self) -> &ClientInfo {
        &self.info
    }

    fn respond(&self, _: ChatRequest) -> ChatStream {
        let (ends, is_silent) = (Arc::clone(&self.ends), self.is_silent);
        let stream = ChatStream::generate(move |out| async move {
            out.send(update(vec![Content::text("first")])).await;
            if is_silent {
                std::future::pending::<()>().await;
            }
            out.send(update(vec![Content::text("second")])).await;
            Ok(ChatResponse::default())
        });
        stream.cleanup(async move {
            ends.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }
}

/// A caller that gives up stops the run, and then the stream of the model ends in order.
#[tokio::test]
async fn test_streaming_loop_releases_active_inner_stream() {
    for end in ["full_consumption", "early_close", "cancellation"] {
        let ends = Arc::new(AtomicUsize::new(0));
        let client = Counted {
            info: ClientInfo::default(),
            ends: Arc::clone(&ends),
            is_silent: end == "cancellation",
        };
        let agent_loop = AgentLoop::new(always).max_rounds(1);
        let agent = agent_framework_agent::ChatAgent::builder(client)
            .middleware(MiddlewareSet::new().with_agent(agent_loop))
            .build()
            .unwrap();
        let stop = StopToken::new();
        let mut stream = agent.run("start").stop(&stop).stream();
        in_time(async {
            stream.next().await.unwrap().unwrap();
            match end {
                "early_close" => stream.close().await.unwrap(),
                "cancellation" => {
                    stop.stop("the caller gave up");
                    let error = stream.finish().await.unwrap_err();
                    assert_eq!(error.kind(), ErrorKind::Cancelled);
                }
                _ => {
                    stream.finish().await.unwrap();
                }
            }
        })
        .await;
        assert_eq!(ends.load(Ordering::SeqCst), 1, "{end}");
    }
}

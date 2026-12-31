//! The limit for the time. The clock of these tests stands still, and goes on when everybody waits.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, ChatResponse, ChatResponseUpdate, Content, Error, ErrorKind, MergeMode, Result,
    Role, UsageDetails,
};
use agent_framework_core::{
    AgentContext, AgentExt as _, BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo,
    MiddlewareSet, Session, StopToken, StreamWatch, from_fn,
};
use agent_framework_harness::looping::{
    AgentLoop, EXIT_REASON, Judge, LoopBudget, LoopReport, Pricing,
};
use agent_framework_testkit::{FakeClient, Reply, in_time, say, update};
use futures_util::StreamExt as _;
use tokio::sync::Notify;
use tokio::time::sleep;

use super::approvals::request;
use super::turn_end::Ends;
use super::{Seen, alone, always, looping};
use crate::talk::Talk;

const LIMIT: Duration = Duration::from_millis(200);
const LONGER: Duration = Duration::from_millis(250);

fn time_limit() -> LoopBudget {
    LoopBudget {
        max_duration: Some(LIMIT),
        ..LoopBudget::default()
    }
}

fn limited() -> AgentLoop {
    AgentLoop::new(always).budget(time_limit())
}

fn usage(total: i64) -> Content {
    Content::usage(UsageDetails::new().with(UsageDetails::TOTAL, total))
}

fn report_of(error: &Error) -> &LoopReport {
    error.detail::<LoopReport>().unwrap()
}

fn reason(answer: &AgentResponse) -> Option<&str> {
    answer.additional_properties.get(EXIT_REASON)?.as_str()
}

/// The session keeps the round that ended, also in a fresh context.
#[tokio::test(start_paused = true)]
async fn test_loop_budget_preserves_completed_session_when_deadline_expires_between_iterations() {
    for is_streamed in [false, true] {
        let once = Ends::once();
        let agent_loop = limited().fresh_context().next_input_async(|_| async {
            sleep(LONGER).await;
            Ok(Some(vec!["never dispatched".into()]))
        });
        let mut first = say("first");
        first.conversation_id = Some("conv-1".to_owned());
        let client = FakeClient::new([first]).with_info(ClientInfo {
            stores_by_default: true,
            ..ClientInfo::default()
        });
        let agent = ChatAgent::builder(client.clone())
            .middleware(MiddlewareSet::new().with_agent(agent_loop))
            .provider(once.clone());
        let talk = Talk {
            client,
            agent: agent.build().unwrap(),
            session: Session::new(),
            is_streamed,
        };
        let played = talk.run("start").await;
        let mut roles = played.updates.iter().map(|update| &update.role);
        assert!(!roles.any(|role| *role == Some(Role::USER)));
        let answer = played.response();
        assert!(!answer.text().contains("never dispatched"));
        assert_eq!(talk.client.calls(), 1);
        assert_eq!(talk.session.service_id(), Some("conv-1".into()));
        assert_eq!(once.count(), 1);
        assert_eq!(reason(answer), Some("time_budget_exceeded"));
    }
}

#[tokio::test(start_paused = true)]
async fn test_streaming_loop_budget_starts_on_first_consumption() {
    let talk = looping(limited().max_rounds(1), &["completed"]);
    let stream = talk.agent.run("start").stream();
    sleep(LONGER).await;
    let answer = in_time(stream.finish()).await.unwrap();
    assert_eq!(answer.text(), "completed");
    assert_eq!(reason(&answer), Some("iteration_cap_reached"));
}

#[tokio::test(start_paused = true)]
async fn test_non_streaming_loop_budget_finishes_inflight_iteration_before_stopping() {
    let slow = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            sleep(LONGER).await;
            next.run(context).await
        })
    });
    let judge = FakeClient::default();
    let budget = LoopBudget {
        max_tokens: Some(1),
        max_cost: Some(0.25),
        prices: Some(Pricing::function(|_| 0.25)),
        ..time_limit()
    };
    let agent_loop = AgentLoop::judged_by(Judge::new(judge.clone())).budget(budget);
    let middleware = MiddlewareSet::new().with_agent(agent_loop).with_agent(slow);
    let talk = Talk::build(|agent| agent.middleware(middleware));
    let mut completed = say("completed");
    completed.usage_details = Some(UsageDetails::new().with(UsageDetails::TOTAL, 50));
    talk.then(completed);
    let played = alone(&talk, "start").await;
    let answer = played.response();
    assert_eq!((talk.client.calls(), judge.calls()), (1, 0));
    assert_eq!(answer.text(), "completed");
    assert_eq!(reason(answer), Some("time_budget_exceeded"));
    assert_eq!(LoopReport::of(answer).unwrap().run_tokens, Some(50));
}

/// How the second stream of a [`Stalling`] model takes too long.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stall {
    Read,
    Finalizer,
    Consumer,
}

/// Counts how streams end.
#[derive(Clone, Default)]
struct Counts {
    calls: Arc<AtomicUsize>,
    cleanups: Arc<AtomicUsize>,
    finals: Arc<AtomicUsize>,
}

struct Stalling {
    info: ClientInfo,
    counts: Counts,
    stall: Stall,
}

fn add(count: &AtomicUsize) -> usize {
    count.fetch_add(1, Ordering::SeqCst) + 1
}

impl ChatClient for Stalling {
    fn info(&self) -> &ClientInfo {
        &self.info
    }

    fn respond(&self, _: ChatRequest) -> ChatStream {
        let (counts, stall) = (self.counts.clone(), self.stall);
        let cleanups = Arc::clone(&counts.cleanups);
        let stream = ChatStream::generate(move |out| async move {
            let first = update(vec![Content::text("started"), usage(2)]);
            let mut updates = vec![first];
            if add(&counts.calls) == 2 {
                let mut one = update(vec![usage(1)]);
                one.response_id = Some("consumer-stall".to_owned());
                let six = usage(6).with_merge_mode(MergeMode::Replace);
                updates.extend([update(vec![six]), one, update(vec![request()])]);
            }
            let is_second = updates.len() > 1;
            let all: Vec<ChatResponseUpdate> = updates.clone();
            for update in updates {
                out.send(update).await;
            }
            if is_second && stall != Stall::Consumer {
                std::future::pending::<()>().await;
            }
            add(&counts.finals);
            ChatResponse::from_updates(all)
        });
        stream.cleanup(async move {
            add(&cleanups);
            Ok(())
        })
    }
}

/// A stream has no work of its own after its last part, so the first two ways are the same for the loop.
#[tokio::test(start_paused = true)]
async fn test_streaming_loop_budget_aborts_without_releasing_partial_approval() {
    for stall in [Stall::Read, Stall::Finalizer, Stall::Consumer] {
        let (counts, once, priced) = (Counts::default(), Ends::once(), Seen::default());
        let client = Stalling {
            info: ClientInfo::default(),
            counts: counts.clone(),
            stall,
        };
        let sees = priced.clone();
        let price = Pricing::function(move |answer| {
            sees.add(answer.usage_details.clone());
            0.25
        });
        let agent_loop = AgentLoop::new(always).budget(LoopBudget {
            prices: Some(price),
            ..time_limit()
        });
        let agent = ChatAgent::builder(client)
            .middleware(MiddlewareSet::new().with_agent(agent_loop))
            .provider(once.clone())
            .build()
            .unwrap();
        let mut stream = agent.run("start").stream();
        let mut requests = 0;
        let error = in_time(async {
            while let Some(update) = stream.next().await {
                let update = match update {
                    Ok(update) => update,
                    Err(error) => return error,
                };
                let contents = update.contents.iter();
                requests += contents
                    .filter(|content| content.user_input_request)
                    .count();
                let is_stall = update.response_id.as_deref() == Some("consumer-stall");
                if stall == Stall::Consumer && is_stall {
                    sleep(LONGER).await;
                }
            }
            stream.finish().await.unwrap_err()
        })
        .await;
        assert_eq!(error.kind(), ErrorKind::TimedOut, "{stall:?}: {error}");
        let report = report_of(&error);
        assert_eq!(report.run_tokens, Some(2));
        assert_eq!(report.run_cost, Some(0.25));
        assert_eq!(report.interrupted_tokens, Some(7));
        assert_eq!(priced.all().len(), 1);
        assert_eq!(requests, 0);
        assert_eq!(counts.cleanups.load(Ordering::SeqCst), 2);
        assert_eq!(counts.finals.load(Ordering::SeqCst), 1);
        assert_eq!(once.count(), 0);
    }
}

/// Remembers whether the stream ended with an error.
struct EndsWith(Seen<bool>);

impl StreamWatch<ChatResponseUpdate, ChatResponse> for EndsWith {
    fn end(&mut self, end: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        self.0.add(end.is_err());
        Box::pin(std::future::ready(end))
    }
}

/// A model that says one word and is silent then.
struct Quiet {
    info: ClientInfo,
    ends: Seen<bool>,
}

impl ChatClient for Quiet {
    fn info(&self) -> &ClientInfo {
        &self.info
    }

    fn respond(&self, _: ChatRequest) -> ChatStream {
        let stream = ChatStream::generate(|out| async move {
            out.send(update(vec![Content::text("started")])).await;
            std::future::pending().await
        });
        stream.watch(EndsWith(self.ends.clone()))
    }
}

#[tokio::test(start_paused = true)]
async fn test_streaming_loop_budget_timeout_reaches_provider_through_function_invocation() {
    let ends = Seen::default();
    let client = Quiet {
        info: ClientInfo::default(),
        ends: ends.clone(),
    };
    let agent = ChatAgent::builder(client)
        .middleware(MiddlewareSet::new().with_agent(limited()))
        .build()
        .unwrap();
    let mut stream = agent.run("start").stream();
    let error = in_time(async {
        loop {
            match stream.next().await.unwrap() {
                Ok(_) => sleep(LONGER).await,
                Err(error) => return error,
            }
        }
    })
    .await;
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    assert_eq!(ends.all(), [true]);
}

#[tokio::test(start_paused = true)]
async fn test_streaming_loop_budget_closes_stream_installed_during_timed_out_setup() {
    let cleanups = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&cleanups);
    let slow = from_fn(move |context: &mut AgentContext, next| {
        let counted = Arc::clone(&counted);
        Box::pin(async move {
            next.run(context).await?;
            context.change_reply(|reply| {
                reply.cleanup(async move {
                    add(&counted);
                    Ok(())
                })
            });
            std::future::pending().await
        })
    });
    let middleware = MiddlewareSet::new().with_agent(limited()).with_agent(slow);
    let talk = Talk::build(|agent| agent.middleware(middleware)).streamed(true);
    let error = alone(&talk, "start").await.end.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut, "{error}");
    assert_eq!(cleanups.load(Ordering::SeqCst), 1);
    assert_eq!(report_of(&error).run_tokens, Some(0));
    assert_eq!(report_of(&error).interrupted_tokens, None);
}

/// A reader that gives up while the round ends can still read the end later.
#[tokio::test(start_paused = true)]
async fn test_streaming_loop_budget_cancellation_during_timeout_cleanup_keeps_failed_readback() {
    let (started, go_on) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let (starts, waits) = (Arc::clone(&started), Arc::clone(&go_on));
    let blocks = from_fn(move |context: &mut AgentContext, next| {
        let (starts, waits) = (Arc::clone(&starts), Arc::clone(&waits));
        Box::pin(async move {
            next.run(context).await?;
            context.change_reply(|reply| {
                reply.cleanup(async move {
                    starts.notify_one();
                    waits.notified().await;
                    Ok(())
                })
            });
            Ok(())
        })
    });
    let middleware = MiddlewareSet::new()
        .with_agent(limited())
        .with_agent(blocks);
    let talk = Talk::build(|agent| agent.middleware(middleware));
    talk.says("partial");
    let mut stream = talk.agent.run("start").stream();
    in_time(async {
        let first = stream.next().await.unwrap().unwrap();
        assert_eq!(first.contents[0].as_text(), Some("partial"));
        sleep(LONGER).await;
        tokio::select! {
            biased;
            _ = stream.next() => panic!("the cleanup has not ended"),
            () = started.notified() => {}
        }
        go_on.notify_one();
        let error = stream.finish().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut, "{error}");
        assert_eq!(report_of(&error).run_tokens, Some(0));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn test_streaming_loop_budget_preserves_unrelated_timeout_and_cancellation() {
    let started = || vec![update(vec![Content::text("started")])];
    let budget = LoopBudget {
        max_duration: Some(Duration::from_secs(10)),
        ..LoopBudget::default()
    };
    let agent_loop = AgentLoop::new(always).budget(budget);

    let talk = looping(agent_loop.clone(), &[]).streamed(true);
    let slow = Error::new(ErrorKind::TimedOut, "provider timeout");
    talk.then(Reply::Broken(started(), slow));
    let error = alone(&talk, "start").await.end.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    assert!(error.to_string().contains("provider timeout"), "{error}");
    assert_eq!(error.detail::<LoopReport>(), None);

    let talk = looping(agent_loop, &[]);
    talk.then(Reply::Silent(started()));
    let stop = StopToken::new();
    let mut stream = talk.agent.run("start").stop(&stop).stream();
    in_time(async {
        stream.next().await.unwrap().unwrap();
        stop.stop("the caller gave up");
        let error = stream.finish().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
    })
    .await;
    assert_eq!(talk.client.open_requests(), 0);
}

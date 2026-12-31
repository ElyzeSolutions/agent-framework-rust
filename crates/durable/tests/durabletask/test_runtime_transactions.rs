//! A turn is saved once, as a whole, or not at all.

use std::sync::{Arc, Mutex};

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, ContextProvider, FinishedTurn, History, Session, Turn};
use agent_framework_durable::worker::{EntityCall, EntityHandler, Fault};
use agent_framework_testkit::{FakeClient, Reply, in_time, say};
use serde_json::json;

use crate::history::{answer, texts};
use crate::host::{Host, Plain, chat};
use crate::service::{builder, codes, durable, host, request, saved_session};

#[tokio::test]
async fn test_committed_completion_is_immutable_against_response_mutation_and_cold_duplicate() {
    let client = FakeClient::new([say("original answer")]);
    let mut host = Host::new(chat(&client));
    let mut first = host.say("original", "immutable").await;
    let original = json!(first);
    first.messages.push(Message::assistant("extra"));
    let again = host.say("original", "immutable").await;
    assert_eq!(json!(again), original);
    assert_eq!((client.calls(), host.writes), (1, 1));
}

#[tokio::test]
async fn test_lost_acknowledgement_requires_fresh_backend_read_and_suppresses_duplicate_execution()
{
    // The scheduler saved the turn, and the worker does not know it. The next delivery brings the new state.
    let client = FakeClient::new([say("reply-1")]);
    let mut host = Host::new(chat(&client));
    let first = host.say("question", "unknown-commit").await;
    host.agent = chat(&client);
    let again = host.say("question", "unknown-commit").await;
    assert_eq!(json!(again), json!(first));
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn test_commit_rejection_reverts_cache_and_requires_a_new_execution() {
    for is_failure in [false, true] {
        let reply = |text: &str| {
            if is_failure {
                Reply::Broken(
                    Vec::new(),
                    Error::new(ErrorKind::ChatClient, "model failed"),
                )
            } else {
                Reply::from(say(text))
            }
        };
        let client = FakeClient::new([reply("reply-1"), reply("reply-2")]);
        let mut host = Host::new(chat(&client));
        host.say("question", "rejected").await;
        // The scheduler did not take it.
        host.saved = None;
        host.agent = chat(&client);
        let second = host.say("question", "rejected").await;
        if is_failure {
            assert_eq!(codes(&second), ["ChatClient"]);
        } else {
            assert_eq!(second.text(), "reply-2");
        }
        let again = host.say("question", "rejected").await;
        assert_eq!(json!(again), json!(second));
        assert_eq!(client.calls(), 2);
    }
}

#[tokio::test]
async fn test_non_streaming_fallback_commits_once_without_replaying_the_model() {
    let agent = Plain::new([Ok(answer("reply-1"))]);
    let mut host = Host::new(agent.durable());
    assert_eq!(host.say("hello", "fallback").await.text(), "reply-1");
    assert_eq!(host.writes, 1);
    assert_eq!(agent.requests.lock().unwrap().len(), 1);
    assert_eq!(host.result_text("fallback"), "reply-1");
}

/// Waits for ever at one place of a run.
#[derive(Clone)]
struct Barrier {
    place: Arc<Mutex<Option<&'static str>>>,
    reached: Arc<tokio::sync::Notify>,
}

impl Barrier {
    async fn wait(&self, place: &str) {
        let is_here = *self.place.lock().unwrap() == Some(place);
        if is_here {
            self.reached.notify_one();
            std::future::pending::<()>().await;
        }
    }
}

impl ContextProvider for Barrier {
    fn id(&self) -> &'static str {
        "barrier"
    }

    fn before_run<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            self.wait("before_run").await;
            Ok(())
        })
    }

    fn after_run<'a>(&'a self, _: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            self.wait("after_run").await;
            Ok(())
        })
    }
}

#[tokio::test]
async fn test_cancellation_boundaries_roll_back_state_and_cleanup_binding() {
    for place in ["before_run", "model", "after_run"] {
        for is_stop in [false, true] {
            let barrier = Barrier {
                place: Arc::new(Mutex::new(Some(place))),
                reached: Arc::default(),
            };
            let reached = Arc::clone(&barrier.reached);
            let model = Reply::decide(move |_| {
                if place == "model" {
                    reached.notify_one();
                    return Reply::Silent(Vec::new());
                }
                Reply::from(say("boundary answer"))
            });
            let client = FakeClient::new([model]);
            let agent = durable(builder(&client).provider(barrier.clone()));
            let mut host = host(agent);
            let before = host.saved.clone();

            let input = request("interrupted", &["B"]);
            let mut call = EntityCall::new(host.entity.clone(), "run", Some(input.clone()));
            call.state.clone_from(&host.saved);
            let ending = call.ending.clone();
            let run = host.agent.call(call);
            if is_stop {
                let stop = async {
                    barrier.reached.notified().await;
                    ending.stop("the worker ends");
                };
                let (end, ()) = in_time(async { tokio::join!(run, stop) }).await;
                assert!(matches!(end, Err(Fault::Redeliver)), "{place}");
            } else {
                // The worker drops the run.
                in_time(async {
                    tokio::select! {
                        _ = run => panic!("the run cannot end"),
                        () = barrier.reached.notified() => {}
                    }
                })
                .await;
            }
            assert_eq!(host.saved, before);
            assert_eq!(client.open_requests(), 0);

            *barrier.place.lock().unwrap() = None;
            let next = FakeClient::new([say("boundary answer")]);
            host.agent = durable(builder(&next).provider(barrier));
            let answer = host.run(input.clone()).await;
            assert_eq!(answer.text(), "boundary answer");
            assert_eq!(json!(host.run(input).await), json!(answer));
            assert_eq!((host.writes, next.calls()), (1, 1));
        }
    }
}

/// Leaves a value in the history that no conversation can have.
#[derive(Clone)]
struct BadHistory(Arc<Mutex<bool>>);

impl ContextProvider for BadHistory {
    fn id(&self) -> &'static str {
        "bad"
    }

    // It is before the history in the list, so its end comes after the one of the history.
    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        if *self.0.lock().unwrap() {
            turn.session
                .set("in_memory", json!({"messages": "no list"}));
        }
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test]
async fn test_final_flush_failure_rolls_back_local_state_and_unbinds() {
    for is_per_call in [false, true] {
        let is_bad = Arc::new(Mutex::new(false));
        let client = FakeClient::new(["answer-1", "answer-2", "answer-3"].map(say));
        let agent = builder(&client)
            .provider(BadHistory(Arc::clone(&is_bad)))
            .provider(History::new(SessionHistory::new()))
            .save_each_call(is_per_call);
        let mut host = Host::of(durable(agent), "thread");
        host.run(request("previous", &["A"])).await;
        let before = host.saved.clone();

        *is_bad.lock().unwrap() = true;
        let error = host.refuse(request("flush-failed", &["B"])).await;
        assert!(error.message().contains("working buffer"), "{error}");
        assert_eq!((host.saved.clone(), host.writes), (before, 1));

        *is_bad.lock().unwrap() = false;
        let answer = host.run(request("flush-failed", &["B"])).await;
        assert_eq!(answer.text(), "answer-3");
        assert_eq!(host.writes, 2);
        let last = client.requests().pop().unwrap();
        let sent: Vec<_> = last.messages.visible().cloned().collect();
        assert_eq!(texts(&sent), ["A", "answer-1", "B"]);
        let session: Session = serde_json::from_value(saved_session(&host)).unwrap();
        assert!(!session.contains("in_memory"));
    }
}

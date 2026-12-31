//! Middleware and providers around a run that somebody stops.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::{
    AgentContext, BoxFuture, ContextProvider, Halt, MiddlewareSet, Turn, from_fn,
};
use agent_framework_engine::{SaveGate, enqueue_messages};

use agent_framework_testkit::recorded;

use super::*;

/// Nobody allowed the answer yet, so it must not be in the session.
#[tokio::test]
async fn an_answer_behind_a_gate_does_not_stay() {
    for (end, saves_each_call) in WAYS {
        let check = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move {
                let gate = SaveGate::new();
                let held = gate.hold()?;
                context.request.values = context.request.values.clone().with(gate);
                next.run(context).await?;
                context.change_reply(|reply| {
                    reply.cleanup(async move {
                        drop(held);
                        Ok(())
                    })
                });
                Ok(())
            })
        });
        let client = FakeClient::new([cut(half("a secret")), say("good").into()]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let plain = agent.clone().build().unwrap();
        let agent = agent.middleware(MiddlewareSet::new().with_agent(check));
        let agent = agent.build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("a").session(&session).stop(&stop);
        read_and_end(run.stream(), end, &stop, |update| !update.text().is_empty()).await;
        let got = ask_next(&plain, &client, &session).await;
        assert_eq!(got, ["user:text:a", "user:text:next"], "{end:?}");
    }
}

/// The reader gets the second answer, so the first one is not a stopped answer of the conversation.
#[tokio::test]
async fn an_answer_that_a_middleware_left_does_not_stay() {
    let client = FakeClient::new([cut(half("first")), say("second").into(), say("good").into()]);
    let twice = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            let mut first = context.reply.take().unwrap();
            first.next().await.unwrap()?;
            drop(first);
            next.run(context).await
        })
    });
    let agent = builder(&client).middleware(MiddlewareSet::new().with_agent(twice));
    let agent = agent.build().unwrap();
    let session = Session::new();
    let run = agent.run("a").session(&session).stream();
    assert_eq!(in_time(run.finish()).await.unwrap().text(), "second");
    let expected = ["user:text:a", "assistant:text:second"];
    assert_eq!(describe(&saved_history(&session)), expected);
    assert_eq!(recorded(&session), []);
}

/// The middleware reads a part, refuses it, and gives another answer. Then the reader leaves.
#[tokio::test]
async fn an_answer_that_a_middleware_refused_does_not_stay() {
    for (end, is_early) in WAYS {
        let refuse = from_fn(move |context: &mut AgentContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                context.change_reply(|mut reply| {
                    AgentStream::generate(move |out| async move {
                        if !is_early {
                            out.send(AgentResponseUpdate::new(half("wait"))).await;
                        }
                        reply.next().await;
                        drop(reply);
                        out.send(AgentResponseUpdate::new(half("no"))).await;
                        pending().await
                    })
                });
                Ok(())
            })
        });
        let client = FakeClient::new([cut(half("a secret"))]);
        let agent = builder(&client).middleware(MiddlewareSet::new().with_agent(refuse));
        let agent = agent.build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("a").session(&session).stop(&stop);
        read_and_end(run.stream(), end, &stop, |update| update.text() == "no").await;
        assert_eq!(recorded(&session), []);
        assert_eq!(saved_history(&session), []);
    }
}

/// An error of a layer around the run is no stop of a person.
#[tokio::test]
async fn an_answer_that_fails_in_a_layer_does_not_stay() {
    let refuse = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            context.change_reply(|reply| {
                reply.expand(
                    |update| match update.text().as_str() {
                        "a secret" => Err(agent_framework_core::types::Error::new(
                            ErrorKind::Middleware,
                            "refused",
                        )),
                        _ => Ok([update]),
                    },
                    |_, answer| Ok(answer),
                )
            });
            Ok(())
        })
    });
    let client = FakeClient::new([cut(half("a secret"))]);
    let agent = builder(&client).middleware(MiddlewareSet::new().with_agent(refuse));
    let agent = agent.build().unwrap();
    let session = Session::new();
    let run = agent.run("a").session(&session).stream();
    let error = in_time(run.finish()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Middleware);
    assert_eq!(session.state().unwrap_or_default().get("in_memory"), None);
    assert_eq!(recorded(&session), []);
}

/// A provider that waits before the run, for example for a search.
struct Waits(Arc<AtomicUsize>);

impl ContextProvider for Waits {
    fn id(&self) -> &'static str {
        "waits"
    }

    fn before_run<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                pending::<()>().await;
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn a_question_stays_when_a_provider_still_works() {
    for (end, saves_each_call) in WAYS {
        let client = FakeClient::new([say("good")]);
        let count = Arc::new(AtomicUsize::new(0));
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.provider(Waits(Arc::clone(&count))).build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("a").session(&session).stop(&stop);
        let mut stream = run.stream();
        read_until(&mut stream, || count.load(Ordering::SeqCst) == 1).await;
        end_now(stream, end, &stop).await;
        assert!(session.begin_run().is_ok(), "the session is free");
        let got = ask_next(&agent, &client, &session).await;
        assert_eq!(got, ["user:text:a", "user:text:next"], "{end:?}");
    }
}

/// A provider that fails is an error, and the caller sends the question again.
#[tokio::test]
async fn a_middleware_that_ends_the_run_leaves_nothing() {
    let halt = from_fn(|_: &mut AgentContext, _| Box::pin(async { Err(Halt::Stop) }));
    let client = FakeClient::default();
    let agent = builder(&client).middleware(MiddlewareSet::new().with_agent(halt));
    let agent = agent.build().unwrap();
    let session = Session::new();
    in_time(agent.run("a").session(&session)).await.unwrap();
    assert_eq!(recorded(&session), []);
}

/// The person wrote it during the run, and the half answer is about it.
#[tokio::test]
async fn a_late_message_stays_before_the_half_answer() {
    for (end, saves_each_call) in WAYS {
        let client = FakeClient::new([cut(half("half")), say("good").into()]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        enqueue_messages(&session, [Message::user("be short")]).unwrap();
        let run = agent.run("a").session(&session).stop(&stop);
        read_and_end(run.stream(), end, &stop, |update| !update.text().is_empty()).await;
        let got = ask_next(&agent, &client, &session).await;
        let expected = [
            "user:text:a",
            "user:text:be short",
            "assistant:text:half",
            "user:text:next",
        ];
        assert_eq!(got, expected, "{end:?} {saves_each_call}");
    }
}
